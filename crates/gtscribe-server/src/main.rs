use gtscribe_server::{serve, Config};
use std::net::TcpListener;
use std::process::ExitCode;

const USAGE: &str = "\
usage: gtscribe-server [--listen ADDR] [--allow-origin ORIGIN]... [--max-sessions N]
                       [--max-seconds N] [--idle-seconds N] [--format] [--punctuate] [--punctuation-model LANG=FILE]... [--grammar] [--clean] [--auto-stop S] [--steady-level] [--locale L] [--profile FILE]
                       [--max-upload-mb N] [--max-sessions-per-visitor N]
                       [--minutes-per-visitor-per-hour N] [--behind-proxy]
                       [--pass-secret FILE] [--block-member ID]... [--max-sessions-per-member N]

  --listen ADDR        address to bind (default 127.0.0.1:8787)
  --allow-origin O     allow pages from this origin, e.g. https://forum.example
                       (repeatable; without it any origin is accepted, which
                       is only sensible on localhost)
  --max-sessions N     simultaneous sessions (default 16)
  --max-seconds N      longest session (default 120)
  --idle-seconds N     drop a session that sends nothing for N seconds (default 30)
  --max-upload-mb N    largest recording POST /transcribe accepts (default 64)
  --max-sessions-per-visitor N
                       simultaneous sessions from one address (an IPv6 /64
                       counts as one); default no limit. For a public relay
  --minutes-per-visitor-per-hour N
                       minutes of sessions one address may use in any hour;
                       a session is cut to what is left. Default no limit
  --behind-proxy       a reverse proxy on this machine forwards the visitors
                       (nginx, Caddy, a Cloudflare tunnel in Docker): count
                       each by the last X-Forwarded-For address of
                       connections from this machine or a private address,
                       not as one visitor
  --pass-secret FILE   a secret shared with a site that gives its members
                       passes (docs/relay-api.md): a session whose URL has a
                       valid pass= skips the per-visitor limits
  --block-member ID    refuse sessions on passes for this member (the site's
                       user ID; repeatable)
  --max-sessions-per-member N
                       simultaneous sessions on one member's passes; default
                       no limit
  --format             capitalize sentences in results
  --punctuate          also add punctuation: in full to the final result, and
                       to partials once settled (never taken back)
  --punctuation-model LANG=FILE
                       with --punctuate: punctuate that language too when a
                       client asks for it (es=models/punct-es.bin; may be
                       given several times). Other languages get capitals only
  --grammar            also fix certain grammar slips in the final result
  --clean              leave out of the final result stutters, restarts and
                       you know or I mean as fillers (English)
  --auto-stop S        finish a session by itself after S seconds of quiet
                       following speech
  --steady-level       raise speech that falls far below the loudest so far
                       before it is sent on (a second speaker further from
                       the microphone is otherwise mostly left out). Not for
                       noisy places: it raises background talk too
  --locale L           recognition language (default en_US); a client can ask
                       for another one per session with /ws?locale=es_ES.
                       Grammar fixes apply to English only
  --profile FILE       request profile, as for `gtscribe --profile`: what is
                       sent to the service, with fallbacks after --- lines
                       (see docs/api-drift.md)

Serves a test page at /, the browser client at /gtscribe.js, the WebSocket
at /ws, and POST /transcribe for a whole recording (WAV or raw PCM in, the
final record as JSON out: curl --data-binary @clip.wav HOST/transcribe). Put a TLS-terminating reverse proxy in front for anything but localhost:
browsers only give microphone access to https pages.
";

fn main() -> ExitCode {
    let mut config = Config::default();
    let mut listen = "127.0.0.1:8787".to_owned();
    let mut locale: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |name: &str| {
            args.next()
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or(format!("{name} needs a number"))
        };
        let result = match arg.as_str() {
            "--listen" => args
                .next()
                .map(|v| listen = v)
                .ok_or("--listen needs an address".to_owned()),
            "--allow-origin" => args
                .next()
                .map(|v| {
                    config
                        .allowed_origins
                        .push(v.trim_end_matches('/').to_owned())
                })
                .ok_or("--allow-origin needs an origin".to_owned()),
            "--max-sessions" => number("--max-sessions").map(|n| config.max_sessions = n as usize),
            "--max-seconds" => number("--max-seconds").map(|n| config.max_seconds = n),
            "--idle-seconds" => number("--idle-seconds").map(|n| config.idle_seconds = n),
            "--max-sessions-per-visitor" => number("--max-sessions-per-visitor")
                .map(|n| config.max_sessions_per_visitor = n as usize),
            "--minutes-per-visitor-per-hour" => number("--minutes-per-visitor-per-hour")
                .map(|n| config.seconds_per_visitor_per_hour = n.saturating_mul(60)),
            "--behind-proxy" => {
                config.behind_proxy = true;
                Ok(())
            }
            "--pass-secret" => {
                args.next()
                    .ok_or("--pass-secret needs a file".to_owned())
                    .and_then(|f| std::fs::read(&f).map_err(|e| format!("{f}: {e}")))
                    .and_then(|bytes| {
                        let secret = String::from_utf8_lossy(&bytes).trim().as_bytes().to_vec();
                        if secret.len() < 16 {
                            return Err("--pass-secret: the secret must be 16 characters or more"
                                .to_owned());
                        }
                        config.pass_secret = Some(secret);
                        Ok(())
                    })
            }
            "--block-member" => number("--block-member").map(|n| config.blocked_members.push(n)),
            "--max-sessions-per-member" => number("--max-sessions-per-member")
                .map(|n| config.max_sessions_per_member = n as usize),
            "--max-upload-mb" => number("--max-upload-mb")
                .map(|n| config.max_upload_bytes = n.saturating_mul(1 << 20)),
            "--format" => {
                config.format = true;
                Ok(())
            }
            "--steady-level" => {
                config.upstream.steady_level = true;
                Ok(())
            }
            "--auto-stop" => args
                .next()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|s| s.is_finite() && *s >= 0.2)
                .map(|s| config.auto_stop_seconds = s)
                .ok_or("--auto-stop needs seconds (0.2 or more)".to_owned()),
            "--locale" => match args.next() {
                Some(l) if !l.is_empty() => {
                    config.upstream.profile.locale = l.clone();
                    config
                        .upstream
                        .fallback_profiles
                        .iter_mut()
                        .for_each(|p| p.locale = l.clone());
                    locale = Some(l);
                    Ok(())
                }
                _ => Err("--locale needs a value such as en_GB".to_owned()),
            },
            "--profile" => match args
                .next()
                .map(|path| (std::fs::read_to_string(&path), path))
            {
                Some((Ok(text), path)) => match gtscribe_core::wire::Profile::parse_list(&text) {
                    Ok(mut profiles) => {
                        // --locale wins over the file, whichever comes first.
                        if let Some(l) = &locale {
                            profiles.iter_mut().for_each(|p| p.locale = l.clone());
                        }
                        config.upstream.profile = profiles.remove(0);
                        config.upstream.fallback_profiles = profiles;
                        Ok(())
                    }
                    Err(e) => Err(format!("{path}: {e}")),
                },
                Some((Err(e), path)) => Err(format!("{path}: {e}")),
                None => Err("--profile needs a file".to_owned()),
            },
            "--punctuate" => {
                config.punctuate = true;
                Ok(())
            }
            "--grammar" => {
                config.grammar = true;
                Ok(())
            }
            "--clean" => {
                config.clean = true;
                Ok(())
            }
            "--punctuation-model" => {
                let value = args.next().unwrap_or_default();
                match value.split_once('=') {
                    Some((language, path)) => std::fs::read(path)
                        .map_err(|e| format!("{path}: {e}"))
                        .and_then(|bytes| {
                            gtscribe_auto::Language::from_model(&bytes, language)
                                .map_err(|e| format!("{path}: {e}"))
                        })
                        .map(|model| {
                            config
                                .languages
                                .insert(language.to_ascii_lowercase(), std::sync::Arc::new(model));
                        }),
                    None => Err(
                        "--punctuation-model needs LANGUAGE=FILE, such as es=models/punct-es.bin"
                            .to_owned(),
                    ),
                }
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => Err(format!("unknown option {other}")),
        };
        if let Err(e) = result {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    let listener = match TcpListener::bind(&listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: cannot listen on {listen}: {e}");
            return ExitCode::from(1);
        }
    };
    eprintln!("gtscribe-server listening on http://{listen}");
    serve(listener, config);
    ExitCode::SUCCESS
}
