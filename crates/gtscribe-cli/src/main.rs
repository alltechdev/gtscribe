//! `gtscribe` command line: decode, build-request, transcribe.
//!
//! Partial records go to stderr and the final record to stdout, one JSON
//! object per line. Exit status: 0 success, 1 error, 130 cancelled.

mod numbers;
mod score;

use gtscribe_core::{wire, CancelToken, Error, Options, StreamingSession, Transcript};
use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "\
usage:
  gtscribe decode <response.bin>
      Decode a saved HTTP response body offline.
  gtscribe build-request <audio> <output.bin>
      Build the binary upload body offline (raw PCM or WAV, as for transcribe).
  gtscribe transcribe <audio | -> [--paced] [--timeout SECONDS] [--no-partials] [--text] [--times]
      Send audio to Google: a WAV file (any sample rate, channels and usual
      encoding; converted to what the service takes) or raw s16le 16 kHz
      mono PCM. '-' reads stdin, WAV or raw alike.
      --mic          dictate from the default microphone instead (live, as
                     with '-'; needs a build with the cargo feature mic)
      --paced        send a file at recording speed
      --timeout      overall deadline in seconds
      --no-partials  print only the final record
      --text         print only the final text, as one plain line
      --times        add elapsed seconds to every record
      --text-mode M  raw (default), sentences (capitalize), commands (also
                     turn spoken words like comma or new line into symbols),
                     or auto (add punctuation automatically; partials show
                     marks once two words follow them and never take them
                     back, the final result is punctuated in full; pauses
                     in the audio help place commas and sentence ends, for
                     files at any speed and for live input)
      --punctuation-model FILE
                     with --text-mode auto: punctuate with this model instead
                     of the built-in English one (models/punct-es.bin, -de,
                     -fr, -it, -pt, -nl, -pl, -ru, -id, -tr, -uk, -vi,
                     -ko, -hi, -he, -ar; use with --locale).
                     Spanish questions get their opening mark; the English
                     capital and grammar steps are left out
      --grammar      also fix certain grammar slips in the final result
                     (they was -> they were); needs a --text-mode
      --clean        leave out of the final result words said but not meant:
                     stutters (the the), restarts, and you know or I mean
                     as fillers (English; off by default)
      --details      add the segments to the final record: where each is in
                     the audio, its confidence and the other readings
      --identifier   never rewrite the text (codes, identifiers)
      --continue-after S
                     live input: go on in a new session at the first pause
                     once this one is S seconds old (default 240)
      --no-continue  live input: do not go on in a new session when this one
                     nears the service's five-minute limit (it then ends
                     with an error there)
      --steady-level raise speech that falls far below the loudest so far
                     before it is sent: the service leaves out most of what
                     is said 20 dB below earlier speech (a second speaker
                     further from the microphone). Not for noisy places:
                     it raises people talking in the background too
      --stats        report peak memory and CPU time on stderr (Linux, Android)
                     and, for live input, how many upstream sessions it took
      --auto-stop S  with '-': stop by itself once speech is followed by S
                     seconds of quiet, instead of waiting for end of input
      --trailing-silence S
                     seconds of silence sent after the last audio (default
                     0.5: a word right before the end is otherwise often
                     lost; 0 sends none)
      --leading-silence S
                     seconds of silence sent before the first audio
                     (default 0; for audio that begins in mid-speech,
                     whose first words are otherwise often left out)
      --locale L     recognition locale (default en_US)
      --profile F    file of key = value lines overriding what is sent to the
                     service: locale, client, os, device, model, application,
                     settings, up_path, down_path, trailing_silence. Lines
                     of only --- separate
                     fallback profiles, tried in order if the service rejects
                     the one before; the final line then names the one used
  gtscribe bench <manifest.tsv> <results.jsonl> [--jobs N] [--paced] [--timeout SECONDS] [--partials]
                 [--retries N] [--locale L] [--trailing-silence S] [--leading-silence S]
                 [--segments]
                 [--chunk-ms MS]
      Transcribe many audio files (raw PCM or WAV) live and record text and
      timings. Manifest lines: id<TAB>path-to-audio[<TAB>anything]. Paths are relative
      to the manifest. One JSON line per clip is appended to the results:
      text or error (with its class), timings, attempts and why each retry
      happened. scripts/bench-summary.sh summarizes a results file.
      --retries N    automatic retries per clip (default 2)
      --trailing-silence S, --leading-silence S   as for transcribe
      --locale L     recognition locale for every clip (default en_US)
      --chunk-ms MS  upload the audio in pieces of MS milliseconds, 10 to 100
                     (default 100)
      --segments     also record the segments of each result (times,
                     confidence, other readings)
      --partials     also record every partial result: when it arrived
                     (seconds since the clip started, like the other times;
                     audio_start_s is when its first audio was sent), its
                     text, and how far into the audio it reaches (seconds)
  gtscribe canary <audio.pcm> --expect TEXT [--evidence DIR] [--known FILE] [--timeout SECONDS]
      Check that the service still behaves as this client expects: transcribe
      known audio live and compare with the expected text. Prints one JSON
      record with a class (ok, wrong-transcript, http-status, framing,
      protobuf, rejected-status, no-completion, network). --evidence saves
      the raw request and responses for replay with `decode`. --known lists
      response fields already seen (one line each: level number wiretype);
      fields not in it are reported as new_fields.
      Exit: 0 ok, 3 the service appears to have changed, 4 network problem.
  gtscribe score <manifest.tsv> <results.jsonl> [--by speaker|length|tag|confidence] [--worst N] [--confusions N]
                 [--plain] [--fold] [--chars] [--no-brackets] [--numbers LANG]
      Word error rate of bench results against the manifest's third column.
      --plain  for other languages: digits and abbreviations are not read
               as English words
      --no-brackets  leave out what the reference has in round brackets
      --numbers LANG  count each number as one token however it is written
                      (digits or the language's words; implies --plain)
      --fold   leave out spelling differences that are not hearing errors
               (Arabic letter forms and vowel marks, separate accents)
      --chars  character error rate: for languages written without spaces,
               and to leave out where words are divided
";

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// How recognized text is rewritten before printing.
#[derive(Clone, Copy, PartialEq)]
enum TextMode {
    Raw,
    Sentences,
    Commands,
    Auto,
}

/// The `"text": ...` part of a record; adds `raw_text` when formatting is on.
fn text_fields(
    raw: &str,
    mode: TextMode,
    identifier: bool,
    grammar: bool,
    clean: bool,
    capitals: gtscribe_text::Capitals,
) -> String {
    let english = capitals == gtscribe_text::Capitals::English;
    let clean = clean && english && !identifier;
    let tidy = |text: String| {
        if clean {
            gtscribe_grammar::clean(&text)
        } else {
            text
        }
    };
    // Punctuation and grammar are for English (another language's
    // punctuation goes through its model, not through here), and so is
    // the capital of the pronoun "I".
    let (mode, grammar) = match mode {
        TextMode::Auto if !english => (TextMode::Sentences, false),
        mode => (mode, grammar && english),
    };
    let sentences = |options| gtscribe_text::format_as(raw, options, capitals);
    if grammar && mode != TextMode::Raw && !identifier {
        let text = if mode == TextMode::Auto {
            gtscribe_auto::auto_format_corrected(raw)
        } else {
            let options = gtscribe_text::Format {
                commands: mode == TextMode::Commands,
                identifier,
                sentence_start: true,
            };
            gtscribe_grammar::correct(&sentences(options)).0
        };
        return format!(
            "\"raw_text\": {}, \"text\": {}",
            json_str(raw),
            json_str(&tidy(text))
        );
    }
    if mode == TextMode::Raw && clean {
        return format!(
            "\"raw_text\": {}, \"text\": {}",
            json_str(raw),
            json_str(&tidy(raw.to_owned()))
        );
    }
    if mode == TextMode::Raw {
        return format!("\"text\": {}", json_str(raw));
    }
    if mode == TextMode::Auto && !identifier {
        return format!(
            "\"raw_text\": {}, \"text\": {}",
            json_str(raw),
            json_str(&tidy(gtscribe_auto::auto_format(raw)))
        );
    }
    let options = gtscribe_text::Format {
        commands: mode == TextMode::Commands,
        identifier,
        sentence_start: true,
    };
    format!(
        "\"raw_text\": {}, \"text\": {}",
        json_str(raw),
        json_str(&tidy(sentences(options)))
    )
}

/// A file handed out at the speed it plays: 32,000 bytes a second.
struct Paced {
    inner: gtscribe_core::Audio<File>,
    started: Option<Instant>,
    served: u64,
}

impl Read for Paced {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let started = *self.started.get_or_insert_with(Instant::now);
        let due = std::time::Duration::from_micros(self.served * 1_000_000 / 32_000);
        if let Some(wait) = due.checked_sub(started.elapsed()) {
            std::thread::sleep(wait);
        }
        let n = self.inner.read(buf)?;
        self.served += n as u64;
        Ok(n)
    }
}

/// A file read as it is sent: pauses in it go to the live punctuator.
struct PauseReader {
    inner: gtscribe_core::Audio<File>,
    detector: gtscribe_core::PauseDetector,
    live: std::sync::Arc<std::sync::Mutex<gtscribe_auto::LivePunctuator>>,
}

impl Read for PauseReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        let pauses = self.detector.push(&buf[..n]);
        let cues = self.detector.take_cues();
        let mut live = self.live.lock().unwrap();
        for p in pauses {
            live.pause_at(p.length.as_secs_f32(), (p.start + p.length).as_secs_f64());
        }
        for c in cues {
            live.cue_at(c.end.as_secs_f64(), c.value);
        }
        Ok(n)
    }
}

fn partial_line(fields: &str, t: Option<f64>) -> String {
    match t {
        Some(t) => format!("{{\"type\": \"partial\", \"t\": {t:.3}, {fields}}}"),
        None => format!("{{\"type\": \"partial\", {fields}}}"),
    }
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("error: {msg}\n\n{USAGE}");
    ExitCode::from(2)
}

fn fail(e: &Error) -> ExitCode {
    if e.is_cancelled() {
        eprintln!("cancelled");
        ExitCode::from(130)
    } else {
        eprintln!("error: {e}");
        ExitCode::from(1)
    }
}

fn decode(path: &str) -> ExitCode {
    let mut file = match File::open(path) {
        Ok(f) => io::BufReader::new(f),
        Err(e) => return fail(&Error::Io(e)),
    };
    let r = wire::read_results(&mut file, &mut |t| {
        eprintln!(
            "{}",
            partial_line(
                &text_fields(
                    t,
                    TextMode::Raw,
                    false,
                    false,
                    false,
                    gtscribe_text::Capitals::English,
                ),
                None
            )
        );
        Ok(())
    });
    match r {
        Ok(text) => {
            println!("{{\"type\": \"final\", \"text\": {}}}", json_str(&text));
            ExitCode::SUCCESS
        }
        Err(e) => fail(&e),
    }
}

fn build_request(pcm: &str, output: &str) -> ExitCode {
    let same = match (std::fs::canonicalize(pcm), std::fs::canonicalize(output)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if same {
        return usage_error("input and output must be different files");
    }
    let run = || -> gtscribe_core::Result<()> {
        let source = File::open(pcm).map_err(Error::Io)?;
        let body = gtscribe_core::build_request(
            gtscribe_core::Audio::new(source),
            &gtscribe_core::new_request_id()?,
        )?;
        std::fs::write(output, body).map_err(Error::Io)
    };
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

#[cfg(feature = "mic")]
fn microphone() -> io::Result<Box<dyn Read + Send>> {
    Ok(Box::new(gtscribe_core::Microphone::open()?))
}

#[cfg(not(feature = "mic"))]
fn microphone() -> io::Result<Box<dyn Read + Send>> {
    Err(io::Error::other(
        "built without the microphone (cargo feature mic)",
    ))
}

fn transcribe(args: &[String]) -> ExitCode {
    let mut path = None;
    let (mut paced, mut partials, mut times) = (false, true, false);
    let mut timeout = None;
    let (mut mode, mut identifier) = (TextMode::Raw, false);
    let mut stats = false;
    let mut grammar = false;
    let mut clean = false;
    let mut profiles = vec![wire::Profile::default()];
    let mut locale = None;
    let mut auto_stop = None;
    let mut trailing = None;
    let mut leading = None;
    let mut details = false;
    let mut text_only = false;
    let mut punctuation_model: Option<Vec<u8>> = None;
    let mut no_continue = false;
    let mut continue_after = None;
    let mut steady_level = false;
    let mut mic = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--paced" => paced = true,
            "--mic" => mic = true,
            "--steady-level" => steady_level = true,
            "--no-partials" => partials = false,
            "--text" => {
                text_only = true;
                partials = false;
            }
            "--times" => times = true,
            "--identifier" => identifier = true,
            "--no-continue" => no_continue = true,
            "--continue-after" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && (1.0..=280.0).contains(&s) => {
                    continue_after = Some(Duration::from_secs_f64(s))
                }
                _ => return usage_error("--continue-after needs seconds (1 to 280)"),
            },
            "--stats" => stats = true,
            "--trailing-silence" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && (0.0..=30.0).contains(&s) => {
                    trailing = Some(Duration::from_secs_f64(s))
                }
                _ => return usage_error("--trailing-silence needs seconds (0 to 30)"),
            },
            "--leading-silence" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && (0.0..=5.0).contains(&s) => {
                    leading = Some(Duration::from_secs_f64(s))
                }
                _ => return usage_error("--leading-silence needs seconds (0 to 5)"),
            },
            "--auto-stop" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && s >= 0.2 => {
                    auto_stop = Some(Duration::from_secs_f64(s))
                }
                _ => return usage_error("--auto-stop needs seconds (0.2 or more)"),
            },
            "--locale" => match it.next() {
                Some(l) if !l.is_empty() => locale = Some(l.clone()),
                _ => return usage_error("--locale needs a value such as en_GB"),
            },
            "--punctuation-model" => match it.next().map(std::fs::read) {
                Some(Ok(bytes)) => punctuation_model = Some(bytes),
                Some(Err(e)) => return fail(&Error::Io(e)),
                None => return usage_error("--punctuation-model needs a file"),
            },
            "--profile" => match it.next().map(std::fs::read_to_string) {
                Some(Ok(text)) => match wire::Profile::parse_list(&text) {
                    Ok(p) => profiles = p,
                    Err(e) => return usage_error(&format!("profile: {e}")),
                },
                Some(Err(e)) => return fail(&Error::Io(e)),
                None => return usage_error("--profile needs a file"),
            },
            "--text-mode" => match it.next().map(String::as_str) {
                Some("raw") => mode = TextMode::Raw,
                Some("sentences") => mode = TextMode::Sentences,
                Some("commands") => mode = TextMode::Commands,
                Some("auto") => mode = TextMode::Auto,
                _ => return usage_error("--text-mode needs raw, sentences, commands or auto"),
            },
            "--grammar" => grammar = true,
            "--clean" => clean = true,
            "--details" => details = true,
            "--timeout" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && s > 0.0 => timeout = Some(Duration::from_secs_f64(s)),
                _ => return usage_error("--timeout needs a positive number of seconds"),
            },
            s if s.starts_with("--") => return usage_error(&format!("unknown option {s}")),
            s if path.is_none() => path = Some(s.to_owned()),
            _ => return usage_error("only one input is accepted"),
        }
    }
    let path = match (path, mic) {
        (Some(_), true) => return usage_error("--mic takes no input file"),
        (None, true) => "-".to_owned(),
        (Some(p), false) => p,
        (None, false) => return usage_error("missing PCM input"),
    };

    let cancel = CancelToken::new();
    {
        let cancel = cancel.clone();
        let _ = ctrlc::set_handler(move || cancel.cancel());
    }
    // Punctuation in another language than English: a model for it, and
    // none of the steps written for English.
    let language = match &punctuation_model {
        Some(bytes) => {
            if grammar {
                return usage_error(
                    "--grammar is for English; leave it out with --punctuation-model",
                );
            }
            let spoken = locale.as_deref().unwrap_or(&profiles[0].locale);
            match gtscribe_auto::Language::from_model(bytes, spoken) {
                Ok(language) => Some(std::sync::Arc::new(language)),
                Err(e) => return usage_error(&format!("--punctuation-model: {e}")),
            }
        }
        None => None,
    };
    // --locale wins over the profile file, for every profile in it.
    if let Some(l) = locale {
        profiles.iter_mut().for_each(|p| p.locale = l.clone());
    }
    let profile = profiles.remove(0);
    let capitals = gtscribe_text::Capitals::of_locale(&profile.locale);
    let english = capitals == gtscribe_text::Capitals::English;
    let mut options = Options {
        timeout,
        cancel: cancel.clone(),
        profile,
        fallback_profiles: profiles,
        ..Options::default()
    };
    if let Some(after) = continue_after {
        options.continue_after = Some(after);
    }
    if no_continue {
        options.continue_after = None;
    }
    options.steady_level = steady_level;
    if let Some(t) = leading {
        options.leading_silence = t;
    }
    if let Some(t) = trailing {
        options.trailing_silence = t;
    }
    let start = Instant::now();
    // In auto mode partials get punctuation that settles instead of
    // flickering (gtscribe_auto::LivePunctuator).
    // Pauses in the audio, found as it is sent, help it place commas and
    // sentence ends (gtscribe_core::PauseDetector).
    // English has its model built in; another language is punctuated
    // only with a model of its own and otherwise gets sentence capitals.
    let auto = mode == TextMode::Auto && !identifier && (english || language.is_some());
    let punctuator = match language {
        Some(language) => gtscribe_auto::LivePunctuator::new().in_language(language),
        None => gtscribe_auto::LivePunctuator::new(),
    };
    let live = std::sync::Arc::new(std::sync::Mutex::new(punctuator));
    let pauses = auto;
    // Where each partial result reaches in the audio: pauses are matched to
    // words by that, so it works at any sending speed.
    let reach = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    options.audio_micros = Some(reach.clone());
    let partial_live = live.clone();
    // How many words at the start of each partial the service marks as
    // settled (the rest may still change).
    let settled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    options.settled_words = Some(settled.clone());
    let on_partial = move |text: &str| {
        // The punctuator follows every partial, shown or not, so that
        // pauses land on the right word.
        let shown = auto.then(|| {
            partial_live.lock().unwrap().partial_at(
                text,
                reach.load(std::sync::atomic::Ordering::SeqCst) as f64 / 1e6,
            )
        });
        if partials {
            let t = times.then(|| start.elapsed().as_secs_f64());
            let mut err = io::stderr().lock();
            let fields = match &shown {
                Some(shown) => format!(
                    "\"raw_text\": {}, \"text\": {}",
                    json_str(text),
                    json_str(shown)
                ),
                None => text_fields(text, mode, identifier, false, false, capitals),
            };
            let fields = format!(
                "{fields}, \"settled_words\": {}",
                settled.load(std::sync::atomic::Ordering::SeqCst)
            );
            let _ = writeln!(err, "{}", partial_line(&fields, t));
        }
    };

    if auto_stop.is_some() && path != "-" {
        return usage_error("--auto-stop is for live input ('-')");
    }
    // Live input: stdin, or a file played at speaking speed. Either is a
    // live session, which may run past the service's five-minute limit
    // (it continues in a new session at a pause).
    let result: gtscribe_core::Result<Transcript> = if path == "-" || paced {
        if path == "-" && paced {
            return usage_error("--paced is for files; stdin is sent as it arrives");
        }
        let input: Box<dyn Read + Send> = if mic {
            match microphone() {
                Ok(m) => m,
                Err(e) => return fail(&Error::Io(e)),
            }
        } else if path == "-" {
            Box::new(gtscribe_core::Audio::new(io::stdin()))
        } else {
            match File::open(&path) {
                Ok(f) => Box::new(Paced {
                    inner: gtscribe_core::Audio::new(f),
                    started: None,
                    served: 0,
                }),
                Err(e) => return fail(&Error::Io(e)),
            }
        };
        // A blocking stdin read cannot be interrupted, so it runs on its own
        // thread and feeds a session that cancellation and deadlines can stop.
        let session = match StreamingSession::start(options, on_partial) {
            Ok(mut s) => {
                if let Some(quiet) = auto_stop {
                    s.detect_end_of_speech(quiet);
                }
                std::sync::Arc::new(std::sync::Mutex::new(Some(s)))
            }
            Err(e) => return fail(&e),
        };
        let (done_tx, done_rx) = std::sync::mpsc::channel::<gtscribe_core::Result<()>>();
        let feeder = session.clone();
        let feeder_live = live.clone();
        std::thread::spawn(move || {
            let mut detector = gtscribe_core::PauseDetector::new();
            let mut stdin = input;
            let mut buf = vec![0u8; 3200];
            let r = loop {
                match stdin.read(&mut buf) {
                    Ok(0) => break Ok(()),
                    Ok(n) => {
                        let mut guard = feeder.lock().unwrap();
                        let Some(s) = guard.as_mut() else {
                            break Ok(());
                        };
                        if let Err(e) = s.write(&buf[..n]) {
                            break Err(e);
                        }
                        if pauses {
                            let found = detector.push(&buf[..n]);
                            let cues = detector.take_cues();
                            let mut live = feeder_live.lock().unwrap();
                            for p in found {
                                live.pause_at(
                                    p.length.as_secs_f32(),
                                    (p.start + p.length).as_secs_f64(),
                                );
                            }
                            for c in cues {
                                live.cue_at(c.end.as_secs_f64(), c.value);
                            }
                        }
                        // The speaker stopped: finish without waiting for
                        // the input to close.
                        if s.speech_ended() {
                            break Ok(());
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => break Err(Error::Io(e)),
                }
            };
            let _ = done_tx.send(r);
        });
        let deadline = timeout.map(|t| start + t);
        let fed = loop {
            match done_rx.recv_timeout(Duration::from_millis(25)) {
                Ok(r) => break r,
                Err(_) if cancel.is_cancelled() => break Err(Error::Cancelled),
                Err(_) if deadline.is_some_and(|d| Instant::now() >= d) => {
                    cancel.cancel();
                    break Err(Error::Timeout(
                        "recognition session deadline exceeded".into(),
                    ));
                }
                Err(_) => {}
            }
        };
        match fed {
            // The feeder may still hold the lock inside a blocked write only
            // if the session is alive; cancellation above unblocks it.
            Err(e) => Err(e),
            Ok(()) => match session.lock().unwrap().take() {
                Some(s) => {
                    if stats {
                        eprintln!(
                            "{{\"type\": \"sessions\", \"upstream\": {}}}",
                            s.upstream_sessions()
                        );
                    }
                    s.finish()
                }
                None => Err(Error::Cancelled),
            },
        }
    } else {
        match File::open(&path) {
            Ok(f) if pauses => {
                let reader = PauseReader {
                    inner: gtscribe_core::Audio::new(f),
                    detector: gtscribe_core::PauseDetector::new(),
                    live: live.clone(),
                };
                gtscribe_core::recognize(reader, paced, &options, on_partial)
            }
            Ok(f) => {
                gtscribe_core::recognize(gtscribe_core::Audio::new(f), paced, &options, on_partial)
            }
            Err(e) => Err(Error::Io(e)),
        }
    };

    if stats {
        eprintln!("{}", usage_line(start.elapsed().as_secs_f64()));
    }
    match result {
        Ok(t) => {
            let time = if times {
                format!("\"t\": {:.3}, ", start.elapsed().as_secs_f64())
            } else {
                String::new()
            };
            // Only present when a fallback profile was needed.
            let used = if t.profile > 0 {
                format!("\"profile\": {}, ", t.profile)
            } else {
                String::new()
            };
            // In auto mode the final text keeps the pauses heard.
            let fields = if auto {
                let text = live.lock().unwrap().finish(&t.text);
                let text = if grammar {
                    gtscribe_grammar::correct(&text).0
                } else {
                    text
                };
                let text = if clean && english {
                    gtscribe_grammar::clean(&text)
                } else {
                    text
                };
                format!(
                    "\"raw_text\": {}, \"text\": {}",
                    json_str(&t.text),
                    json_str(&text)
                )
            } else {
                text_fields(&t.text, mode, identifier, grammar, clean, capitals)
            };
            let confidence = t
                .confidence()
                .map_or(String::new(), |c| format!(", \"confidence\": {c:.3}"));
            let detail = if details {
                format!(", \"segments\": {}", t.segments_json())
            } else {
                String::new()
            };
            if text_only {
                // Just the words, as formatted: for shell pipelines.
                let record: serde_json::Value =
                    serde_json::from_str(&format!("{{{fields}}}")).unwrap_or_default();
                println!("{}", record["text"].as_str().unwrap_or(&t.text));
                return ExitCode::SUCCESS;
            }
            println!("{{\"type\": \"final\", {time}{used}\"channel\": \"{}\", {fields}{confidence}{detail}}}", t.channel.as_str());
            ExitCode::SUCCESS
        }
        Err(e) => fail(&e),
    }
}

/// A reader that hands out at most a fixed number of bytes per read, so the
/// client uploads chunks of that size.
struct Portions<'a>(&'a [u8], usize);

impl std::io::Read for Portions<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.len().min(self.1).min(buf.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

fn bench(args: &[String]) -> ExitCode {
    use std::sync::{Arc, Mutex};
    let (mut pos, mut jobs, mut paced, mut timeout) = (Vec::new(), 4usize, false, 120.0f64);
    let mut retries = 2u32;
    let mut trailing = Options::default().trailing_silence;
    let mut leading = Options::default().leading_silence;
    let mut locale: Option<String> = None;
    let mut keep_segments = false;
    let mut keep_partials = false;
    let mut chunk_bytes = gtscribe_core::wire::CHUNK_BYTES;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--paced" => paced = true,
            "--partials" => keep_partials = true,
            "--chunk-ms" => match it.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(ms) if (10..=100).contains(&ms) => chunk_bytes = ms * 32,
                _ => return usage_error("--chunk-ms needs milliseconds (10 to 100)"),
            },
            "--segments" => keep_segments = true,
            "--locale" => match it.next() {
                Some(l) if !l.is_empty() => locale = Some(l.clone()),
                _ => return usage_error("--locale needs a value such as en_GB"),
            },
            "--retries" => match it.next().and_then(|v| v.parse().ok()) {
                Some(n) => retries = n,
                None => return usage_error("--retries needs a number"),
            },
            "--trailing-silence" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && (0.0..=30.0).contains(&s) => {
                    trailing = Duration::from_secs_f64(s)
                }
                _ => return usage_error("--trailing-silence needs seconds (0 to 30)"),
            },
            "--leading-silence" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && (0.0..=5.0).contains(&s) => {
                    leading = Duration::from_secs_f64(s)
                }
                _ => return usage_error("--leading-silence needs seconds (0 to 5)"),
            },
            "--jobs" => match it.next().and_then(|v| v.parse().ok()) {
                Some(n) if n >= 1 => jobs = n,
                _ => return usage_error("--jobs needs a positive integer"),
            },
            "--timeout" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && s > 0.0 => timeout = s,
                _ => return usage_error("--timeout needs a positive number of seconds"),
            },
            s if s.starts_with("--") => return usage_error(&format!("unknown option {s}")),
            s => pos.push(s.to_owned()),
        }
    }
    if pos.len() != 2 {
        return usage_error("bench needs a manifest and a results file");
    }
    let manifest = match std::fs::read_to_string(&pos[0]) {
        Ok(m) => m,
        Err(e) => return fail(&Error::Io(e)),
    };
    let base = std::path::Path::new(&pos[0])
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let clips: Vec<(String, std::path::PathBuf)> = manifest
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?.to_owned(), base.join(f.next()?)))
        })
        .collect();
    let out = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&pos[1])
    {
        Ok(f) => Arc::new(Mutex::new(f)),
        Err(e) => return fail(&Error::Io(e)),
    };
    let cancel = CancelToken::new();
    {
        let cancel = cancel.clone();
        let _ = ctrlc::set_handler(move || cancel.cancel());
    }
    let total = clips.len();
    let queue = Arc::new(Mutex::new(clips.into_iter()));
    let failures = Arc::new(Mutex::new(0usize));
    let done = Arc::new(Mutex::new(0usize));
    let workers: Vec<_> = (0..jobs)
        .map(|_| {
            let (queue, out, cancel, failures, done) = (queue.clone(), out.clone(), cancel.clone(), failures.clone(), done.clone());
            let locale = locale.clone();
            std::thread::spawn(move || loop {
                let Some((id, path)) = queue.lock().unwrap().next() else { return };
                if cancel.is_cancelled() {
                    return;
                }
                let capture = std::sync::Arc::new(std::sync::Mutex::new(gtscribe_core::Capture::default()));
                let options = Options {
                    timeout: Some(Duration::from_secs_f64(timeout)),
                    cancel: cancel.clone(),
                    retries,
                    trailing_silence: trailing,
                    leading_silence: leading,
                    capture: Some(capture.clone()),
                    ..Options::default()
                };
                let mut options = options;
                if let Some(l) = &locale {
                    options.profile.locale = l.clone();
                }
                // How far into the audio each partial reaches, for --partials.
                let reach = Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
                options.audio_micros = Some(reach.clone());
                let mut first = None;
                let mut partials = 0u32;
                let mut kept: Vec<String> = Vec::new();
                // A WAV file is converted before the clock starts.
                let loaded = std::fs::read(&path).and_then(|bytes| {
                    let mut pcm = Vec::with_capacity(bytes.len());
                    gtscribe_core::Audio::new(&bytes[..]).read_to_end(&mut pcm).map(|_| pcm)
                });
                let start = Instant::now();
                let (audio_s, result) = match loaded {
                    Ok(pcm) => (
                        pcm.len() as f64 / 32_000.0,
                        gtscribe_core::recognize(Portions(&pcm[..], chunk_bytes), paced, &options, |text| {
                            partials += 1;
                            let t = start.elapsed().as_secs_f64();
                            first.get_or_insert(t);
                            if keep_partials {
                                // Time it arrived, the text, and how far into the audio it reaches.
                                match reach.load(std::sync::atomic::Ordering::SeqCst) {
                                    u64::MAX => kept.push(format!("[{t:.3}, {}]", json_str(text))),
                                    micros => kept.push(format!("[{t:.3}, {}, {:.2}]", json_str(text), micros as f64 / 1e6)),
                                }
                            }
                        }),
                    ),
                    Err(e) => (0.0, Err(Error::Io(e))),
                };
                let took = start.elapsed().as_secs_f64();
                let mut line = format!("{{\"id\": {}, \"audio_s\": {audio_s:.3}, \"took_s\": {took:.3}, \"partials\": {partials}", json_str(&id));
                if let Some(f) = first {
                    line.push_str(&format!(", \"first_partial_s\": {f:.3}"));
                }
                {
                    let c = capture.lock().unwrap_or_else(|p| p.into_inner());
                    let retried: Vec<String> = c.retried_after.iter().map(|r| json_str(r)).collect();
                    line.push_str(&format!(", \"attempts\": {}, \"retried_after\": [{}]", c.attempts, retried.join(", ")));
                    if let Some(a) = c.audio_started {
                        line.push_str(&format!(", \"audio_start_s\": {:.3}", a.saturating_duration_since(start).as_secs_f64()));
                    }
                }
                if keep_partials {
                    line.push_str(&format!(", \"partial_times\": [{}]", kept.join(", ")));
                }
                match &result {
                    Ok(t) => {
                        if keep_segments {
                            line.push_str(&format!(", \"segments\": {}", t.segments_json()));
                        }
                        line.push_str(&format!(", \"channel\": \"{}\", \"text\": {}}}", t.channel.as_str(), json_str(&t.text)))
                    }
                    Err(e) => {
                        *failures.lock().unwrap() += 1;
                        line.push_str(&format!(", \"class\": \"{}\", \"error\": {}}}", e.drift_class(), json_str(&e.to_string())));
                    }
                }
                let mut f = out.lock().unwrap();
                let _ = writeln!(f, "{line}");
                let mut d = done.lock().unwrap();
                *d += 1;
                if *d % 25 == 0 || *d == total {
                    eprintln!("{}/{total} done, {} failed", *d, *failures.lock().unwrap());
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    if cancel.is_cancelled() {
        return fail(&Error::Cancelled);
    }
    if *failures.lock().unwrap() > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Peak resident memory and CPU time of this process, from /proc.
fn usage_line(wall: f64) -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
    };
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // Fields after the process name: utime and stime are the 12th and 13th, in clock ticks (100 per second).
    let ticks: u64 = stat
        .rsplit(')')
        .next()
        .map(|r| {
            r.split_whitespace()
                .skip(11)
                .take(2)
                .filter_map(|v| v.parse::<u64>().ok())
                .sum()
        })
        .unwrap_or(0);
    format!(
        "{{\"type\": \"stats\", \"wall_s\": {wall:.2}, \"cpu_ms\": {}, \"peak_rss_kb\": {}, \"threads_peak_hint\": {}}}",
        ticks * 10,
        field("VmHWM:").unwrap_or(0),
        field("Threads:").unwrap_or(0)
    )
}

fn canary(args: &[String]) -> ExitCode {
    use std::sync::{Arc, Mutex};
    let (mut pcm, mut expect, mut evidence, mut known, mut timeout) =
        (None, None, None, None, 60.0f64);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--expect" => expect = it.next().cloned(),
            "--evidence" => evidence = it.next().cloned(),
            "--known" => known = it.next().cloned(),
            "--timeout" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s.is_finite() && s > 0.0 => timeout = s,
                _ => return usage_error("--timeout needs a positive number of seconds"),
            },
            s if s.starts_with("--") => return usage_error(&format!("unknown option {s}")),
            s if pcm.is_none() => pcm = Some(s.to_owned()),
            _ => return usage_error("only one input is accepted"),
        }
    }
    let (Some(pcm), Some(expect)) = (pcm, expect) else {
        return usage_error("canary needs a PCM file and --expect");
    };
    let audio = match std::fs::read(&pcm) {
        Ok(a) => a,
        Err(e) => return fail(&Error::Io(e)),
    };
    let known_fields: Option<std::collections::BTreeSet<(u8, u32, u8)>> = match &known {
        None => None,
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => Some(
                text.lines()
                    .filter_map(|l| {
                        let mut f = l.split_whitespace();
                        Some((
                            f.next()?.parse().ok()?,
                            f.next()?.parse().ok()?,
                            f.next()?.parse().ok()?,
                        ))
                    })
                    .collect(),
            ),
            Err(e) => return fail(&Error::Io(e)),
        },
    };
    let capture = Arc::new(Mutex::new(gtscribe_core::Capture::default()));
    let options = Options {
        timeout: Some(Duration::from_secs_f64(timeout)),
        capture: Some(capture.clone()),
        ..Options::default()
    };
    let start = Instant::now();
    let mut partials = 0u32;
    let result = gtscribe_core::recognize(&audio[..], true, &options, |_| partials += 1);
    let took = start.elapsed().as_secs_f64();
    let cap = capture.lock().unwrap().clone();

    let same = |a: &str, b: &str| score::normalize(a) == score::normalize(b);
    let (class, detail, text) = match &result {
        Ok(t) if same(&t.text, &expect) => ("ok", String::new(), t.text.clone()),
        Ok(t) if t.text.is_empty() => (
            "wrong-transcript",
            "empty transcript for known audio".to_owned(),
            String::new(),
        ),
        Ok(t) => (
            "wrong-transcript",
            "transcript differs from the expected text".to_owned(),
            t.text.clone(),
        ),
        Err(e) => (e.drift_class(), e.to_string(), String::new()),
    };
    let new_fields: Vec<String> = match &known_fields {
        Some(k) => cap
            .unused_fields
            .iter()
            .filter(|f| !k.contains(f))
            .map(|(l, n, w)| format!("\"{l} {n} {w}\""))
            .collect(),
        None => Vec::new(),
    };
    println!(
        "{{\"type\": \"canary\", \"ok\": {}, \"class\": \"{class}\", \"detail\": {}, \"text\": {}, \"took_s\": {took:.2}, \"partials\": {partials}, \"attempts\": {}, \"up_status\": {}, \"down_status\": {}, \"unused_fields\": {}, \"new_fields\": [{}]}}",
        class == "ok",
        json_str(&detail),
        json_str(&text),
        cap.attempts,
        cap.up_status.map_or("null".to_owned(), |s| s.to_string()),
        cap.down_status.map_or("null".to_owned(), |s| s.to_string()),
        cap.unused_fields.len(),
        new_fields.join(", ")
    );
    if let Some(dir) = evidence {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&dir)?;
            let d = std::path::Path::new(&dir);
            std::fs::write(d.join("up-request.bin"), &cap.up_request)?;
            std::fs::write(d.join("up-response.bin"), &cap.up_response)?;
            std::fs::write(d.join("down-response.bin"), &cap.down_response)?;
            let fields: String = cap
                .unused_fields
                .iter()
                .map(|(l, n, w)| format!("{l} {n} {w}\n"))
                .collect();
            std::fs::write(d.join("unused-fields.txt"), fields)
        };
        if let Err(e) = write() {
            eprintln!("error: cannot write evidence: {e}");
        }
    }
    match class {
        "ok" => ExitCode::SUCCESS,
        "network" | "cancelled" | "local" => ExitCode::from(4),
        _ => ExitCode::from(3),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("decode") if args.len() == 2 => decode(&args[1]),
        Some("build-request") if args.len() == 3 => build_request(&args[1], &args[2]),
        Some("transcribe") => transcribe(&args[1..]),
        Some("bench") => bench(&args[1..]),
        Some("canary") => canary(&args[1..]),
        Some("score") => {
            let mut a = score::ScoreArgs {
                manifest: String::new(),
                results: String::new(),
                by: None,
                worst: 0,
                confusions: 0,
                compare: score::Compare::default(),
            };
            let mut pos = Vec::new();
            let mut it = args[1..].iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--by" => a.by = it.next().cloned(),
                    "--plain" => a.compare.plain = true,
                    "--no-brackets" => a.compare.no_brackets = true,
                    "--numbers" => match it
                        .next()
                        .and_then(|l| numbers::LANGUAGES.iter().find(|k| **k == l.as_str()))
                    {
                        Some(language) => {
                            a.compare.numbers = Some(language);
                            a.compare.plain = true;
                        }
                        None => {
                            return usage_error(&format!(
                                "--numbers needs one of: {}",
                                numbers::LANGUAGES.join(" ")
                            ))
                        }
                    },
                    "--fold" => a.compare.fold = true,
                    "--chars" => a.compare.chars = true,
                    "--worst" => a.worst = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
                    "--confusions" => {
                        a.confusions = it.next().and_then(|v| v.parse().ok()).unwrap_or(0)
                    }
                    s if s.starts_with("--") => return usage_error(&format!("unknown option {s}")),
                    s => pos.push(s.to_owned()),
                }
            }
            if pos.len() != 2 {
                return usage_error("score needs a manifest and a results file");
            }
            a.manifest = pos.remove(0);
            a.results = pos.remove(0);
            match score::score(&a) {
                Ok(report) => {
                    print!("{report}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::from(1)
                }
            }
        }
        Some("-h" | "--help" | "help") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("-V" | "--version") => {
            println!("gtscribe {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => usage_error("unknown or incomplete command"),
    }
}
