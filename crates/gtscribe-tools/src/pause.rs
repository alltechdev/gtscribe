//! Pause data for the punctuation model: which silences inside live speech
//! line up with which punctuation marks.

use crate::align::{opcodes, Tag};
use crate::json::Json;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

const FRAME_S: f64 = 0.02;
/// 20 ms at 16 kHz, 16-bit mono.
const FRAME_SAMPLES: usize = 320;

fn walk(dir: &Path, found: &mut dyn FnMut(&Path)) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            walk(&path, found)?;
        } else {
            found(&path);
        }
    }
    Ok(())
}

/// RMS level of every whole 20 ms frame of 16-bit little-endian PCM.
pub fn levels(pcm: &[u8]) -> Vec<u32> {
    pcm.chunks_exact(2 * FRAME_SAMPLES)
        .map(|frame| {
            let sum: f64 = frame
                .chunks_exact(2)
                .map(|s| {
                    let v = f64::from(i16::from_le_bytes([s[0], s[1]]));
                    v * v
                })
                .sum();
            (sum / FRAME_SAMPLES as f64).sqrt() as u32
        })
        .collect()
}

/// The same `count` items for the same list every time, spread over it.
fn sample(ids: &[String], count: usize) -> Vec<String> {
    let mut picked: Vec<String> = ids.to_vec();
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for i in (1..picked.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        picked.swap(i, (state % (i as u64 + 1)) as usize);
    }
    picked.truncate(count);
    picked.sort_unstable();
    picked
}

/// `pause-levels <manifest.tsv>`: the level lines for recordings that are
/// already PCM, one per manifest line (id, file relative to the manifest,
/// reference).
pub fn manifest_levels(args: &[String]) -> Result<(), String> {
    let [manifest] = args else {
        return Err("usage: gtscribe-tools pause-levels <manifest.tsv>".into());
    };
    let dir = Path::new(manifest).parent().unwrap_or(Path::new("."));
    let out = std::io::stdout();
    let mut out = out.lock();
    for line in crate::read(manifest)?.lines() {
        let mut fields = line.split('\t');
        let (Some(id), Some(file)) = (fields.next(), fields.next()) else {
            continue;
        };
        let path = dir.join(file);
        let pcm = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let rms = levels(&pcm)
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "{{\"id\": \"{id}\", \"rms\": [{rms}]}}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `pause-data`: pick LibriSpeech utterances that have punctuated
/// references (LibriSpeech-PC), convert them to 16 kHz PCM and record the
/// level of every 20 ms frame. Writes `<out>/manifest.tsv` (id, pcm path,
/// punctuated reference) for `gtscribe bench` and `<out>/levels.jsonl`
/// (`{"id": ..., "rms": [...]}` per clip).
pub fn prepare(args: &[String]) -> Result<(), String> {
    let usage = "usage: gtscribe-tools pause-data <LibriSpeech-PC manifests dir> <LibriSpeech dir> <out dir> <count> [subset]";
    let (pc_dir, ls_dir, out, count, subset) = match args {
        [a, b, c, d] => (a, b, c, d, "test-clean"),
        [a, b, c, d, e] => (a, b, c, d, e.as_str()),
        _ => return Err(usage.into()),
    };
    let count: usize = count.parse().map_err(|_| usage.to_string())?;

    let mut refs: BTreeMap<String, String> = BTreeMap::new();
    let mut manifests = Vec::new();
    walk(Path::new(pc_dir), &mut |p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.contains(subset) && name.ends_with(".json") {
            manifests.push(p.to_path_buf());
        }
    })?;
    for path in manifests {
        let text = crate::read(&path.to_string_lossy())?;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let rec = Json::parse(line).map_err(|e| format!("{}: {e}", path.display()))?;
            if let (Some(audio), Some(text)) = (
                rec.get("audio_filepath").and_then(Json::str),
                rec.get("text").and_then(Json::str),
            ) {
                refs.insert(crate::stem(audio).to_string(), text.to_string());
            }
        }
    }
    let mut flacs: HashMap<String, std::path::PathBuf> = HashMap::new();
    walk(Path::new(ls_dir), &mut |p| {
        if p.extension().is_some_and(|e| e == "flac") {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                flacs.insert(stem.to_string(), p.to_path_buf());
            }
        }
    })?;
    let ids: Vec<String> = refs
        .keys()
        .filter(|i| flacs.contains_key(*i))
        .cloned()
        .collect();
    println!(
        "{} punctuated references, {} recordings, {} in both",
        refs.len(),
        flacs.len(),
        ids.len()
    );

    let chosen = sample(&ids, count.min(ids.len()));
    let pcm_dir = Path::new(out).join("pcm");
    std::fs::create_dir_all(&pcm_dir).map_err(|e| format!("{}: {e}", pcm_dir.display()))?;
    let create = |name: &str| {
        let path = Path::new(out).join(name);
        std::fs::File::create(&path)
            .map(std::io::BufWriter::new)
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let (mut manifest, mut level_file) = (create("manifest.tsv")?, create("levels.jsonl")?);
    for clip in &chosen {
        let pcm_path = pcm_dir.join(format!("{clip}.pcm"));
        let status = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
            .arg(&flacs[clip])
            .args([
                "-ar",
                "16000",
                "-ac",
                "1",
                "-acodec",
                "pcm_s16le",
                "-f",
                "s16le",
            ])
            .arg(&pcm_path)
            .status()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        if !status.success() {
            return Err(format!("ffmpeg failed on {}", flacs[clip].display()));
        }
        let pcm = std::fs::read(&pcm_path).map_err(|e| format!("{}: {e}", pcm_path.display()))?;
        let reference = refs[clip].split_whitespace().collect::<Vec<_>>().join(" ");
        let rms = levels(&pcm)
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(manifest, "{clip}\tpcm/{clip}.pcm\t{reference}").map_err(|e| e.to_string())?;
        writeln!(level_file, "{{\"id\": \"{clip}\", \"rms\": [{rms}]}}")
            .map_err(|e| e.to_string())?;
    }
    manifest
        .flush()
        .and_then(|()| level_file.flush())
        .map_err(|e| e.to_string())?;
    println!("{} clips written to {out}", chosen.len());
    Ok(())
}

/// Letters, digits, and the vowel signs and combining marks that Indic
/// words are written with (as in the punctuation crate; the vowel marks
/// of Arabic are dropped, since the recognizer writes hardly any).
fn word_char(c: char) -> bool {
    c.is_alphanumeric()
        || (matches!(c, '\u{900}'..='\u{dff}') && !matches!(c, '\u{964}' | '\u{965}' | '\u{970}'))
}

/// A token as a bare lower-case word; empty when it has no letters or digits.
pub fn norm(token: &str) -> String {
    let kept: String = token
        .chars()
        .filter(|c| word_char(*c) || matches!(c, '\'' | '-' | '’'))
        .collect();
    kept.trim_matches(['\'', '-', '’'])
        .to_lowercase()
        .replace('’', "'")
}

/// Words of a punctuated text and the mark after each: `.` `?` `,` or `_`.
pub fn labelled(text: &str) -> (Vec<String>, Vec<char>) {
    let (mut words, mut marks) = (Vec::new(), Vec::new());
    for token in text.split_whitespace() {
        let trailing = token.trim_end_matches(['"', '\'', ')', ']', '”', '’']);
        let mark = match trailing.chars().next_back() {
            Some('.' | '!' | ';' | ':') => '.',
            // The danda, the Arabic semicolon and the Urdu full stop.
            Some('\u{964}' | '\u{965}' | '\u{61b}' | '\u{6d4}') => '.',
            Some('?' | '\u{61f}') => '?',
            Some(',' | '\u{60c}') => ',',
            _ => '_',
        };
        let word = norm(token);
        if word.is_empty() {
            if mark != '_' {
                if let Some(last) = marks.last_mut() {
                    *last = mark;
                }
            }
            continue;
        }
        words.push(word);
        marks.push(mark);
    }
    (words, marks)
}

/// (start, end) in seconds of every quiet run between speech, found the way
/// `gtscribe_core::PauseDetector` finds them in live audio.
pub fn pauses(rms: &[f64]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let (mut noise, mut heard, mut quiet_from) = (160.0_f64, false, None::<usize>);
    // As the detector's meter: the room's level comes back with the sound
    // after digital silence, and three seconds without a quiet frame mean
    // the background has risen to the quietest of them.
    let (mut before_nothing, mut loud_run, mut loud_least) = (None::<f64>, 0u32, f64::MAX);
    let (mut nothing_run, mut measured) = (0u32, 0u32);
    for (i, &v) in rms.iter().enumerate() {
        if v < 4.0 {
            if measured >= 10 {
                before_nothing.get_or_insert(noise);
            }
            nothing_run += 1;
        } else {
            if let (Some(room), true) = (before_nothing.take(), nothing_run >= 25) {
                noise = noise.max(room);
            }
            nothing_run = 0;
        }
        if v > (noise * 3.0).max(160.0) {
            if let (true, Some(from)) = (heard, quiet_from) {
                out.push((from as f64 * FRAME_S, i as f64 * FRAME_S));
            }
            quiet_from = None;
            heard = true;
            loud_run += 1;
            loud_least = loud_least.min(v);
            if loud_run >= 150 {
                noise = noise.max(loud_least / 3.0 * 1.1);
                (loud_run, loud_least) = (0, f64::MAX);
            }
        } else {
            noise += (v.max(1.0) - noise) * 0.05;
            if v >= 4.0 {
                measured += 1;
            }
            quiet_from.get_or_insert(i);
            (loud_run, loud_least) = (0, f64::MAX);
        }
    }
    out
}

/// The reference's mark after each recognized word.
pub fn gold_marks(recognized: &[String], ref_words: &[String], ref_marks: &[char]) -> Vec<char> {
    let mut gold = vec!['_'; recognized.len()];
    for (tag, a0, a1, b0, b1) in opcodes(recognized, ref_words) {
        match tag {
            Tag::Equal => gold[a0..a1].copy_from_slice(&ref_marks[b0..b1]),
            Tag::Replace if a1 - a0 == b1 - b0 => gold[a0..a1].copy_from_slice(&ref_marks[b0..b1]),
            Tag::Replace => gold[a1 - 1] = ref_marks[b1 - 1],
            Tag::Insert if a0 > 0 && ref_marks[b1 - 1] != '_' => gold[a0 - 1] = ref_marks[b1 - 1],
            _ => {}
        }
    }
    if let Some(last) = gold.last_mut() {
        if matches!(*last, '_' | ',') {
            *last = '.';
        }
    }
    gold
}

fn bare_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(norm)
        .filter(|w| !w.is_empty())
        .collect()
}

/// `pause-clips`: one line per clip for the punctuation crate's `pauses`
/// example: id, the recognizer's words, the silence after each word, and the
/// reference mark after each word.
///
/// A pause is given to the last word of the last partial result that arrived
/// before the pause ended plus `lag` (default 0), which is what a live
/// client knows at that moment.
pub fn clips(args: &[String]) -> Result<(), String> {
    let usage = "usage: gtscribe-tools pause-clips <results.jsonl> <manifest.tsv> <levels.jsonl> [lag seconds] [reach | reach-within SECONDS]";
    // With "reach", a pause goes to the words of the last partial whose
    // audio reach (as the service reports it) is not past the pause's end,
    // instead of the last partial that had arrived by then: independent of
    // how fast the audio was sent and of delays on the way.
    // With "reach-within S", a partial that reaches into the pause itself,
    // at least S seconds after it began, is preferred: it cannot hold a
    // word spoken after the pause.
    let (args, by_reach, within) = match args {
        [rest @ .., last] if last == "reach" => (rest, true, None),
        [rest @ .., flag, seconds] if flag == "reach-within" => (
            rest,
            true,
            Some(seconds.parse::<f64>().map_err(|_| usage.to_string())?),
        ),
        _ => (args, false, None),
    };
    let (results, manifest, level_path, lag) = match args {
        [r, m, l] => (r, m, l, 0.0),
        [r, m, l, lag] => (r, m, l, lag.parse::<f64>().map_err(|_| usage.to_string())?),
        _ => return Err(usage.into()),
    };
    let mut refs: HashMap<String, String> = HashMap::new();
    for line in crate::read(manifest)?.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 3 {
            refs.insert(parts[0].to_string(), parts[2].to_string());
        }
    }
    let mut rms: HashMap<String, Vec<f64>> = HashMap::new();
    for line in crate::read(level_path)?
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let rec = Json::parse(line).map_err(|e| format!("{level_path}: {e}"))?;
        if let (Some(id), Some(values)) = (
            rec.get("id").and_then(Json::str),
            rec.get("rms").and_then(Json::arr),
        ) {
            rms.insert(
                id.to_string(),
                values.iter().filter_map(Json::num).collect(),
            );
        }
    }
    let (mut used, mut skipped, mut attached, mut lost) = (0, 0, 0, 0);
    let mut out = std::io::stdout().lock();
    for line in crate::read(results)?
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let rec = Json::parse(line).map_err(|e| format!("{results}: {e}"))?;
        let id = rec.get("id").and_then(Json::str).unwrap_or("");
        let (Some(text), Some(start), Some(reference), Some(levels)) = (
            rec.get("text").and_then(Json::str),
            rec.get("audio_start_s").and_then(Json::num),
            refs.get(id),
            rms.get(id),
        ) else {
            skipped += 1;
            continue;
        };
        let recognized = bare_words(text);
        if recognized.is_empty() {
            skipped += 1;
            continue;
        }
        let partials: Vec<(f64, Vec<String>)> = rec
            .get("partial_times")
            .and_then(Json::arr)
            .unwrap_or(&[])
            .iter()
            .filter_map(|p| {
                let pair = p.arr()?;
                let at = if by_reach {
                    pair.get(2)?.num()?
                } else {
                    pair.first()?.num()? - start
                };
                Some((at, bare_words(pair.get(1)?.str()?)))
            })
            .collect();
        let mut after = vec![0.0_f64; recognized.len()];
        for (s, e) in pauses(levels) {
            let inside = within
                .and_then(|margin| partials.iter().rfind(|(t, _)| *t >= s + margin && *t <= e));
            let Some(words) = inside
                .or_else(|| partials.iter().rfind(|(t, _)| *t <= e + lag))
                .map(|(_, w)| w)
                .filter(|w| !w.is_empty())
            else {
                lost += 1;
                continue;
            };
            // The partial's last word, found at or near the same place in
            // the final text.
            let k = words.len() as isize - 1;
            let hit = [k, k - 1, k + 1, k - 2, k + 2]
                .into_iter()
                .find(|&j| j >= 0 && recognized.get(j as usize) == words.last());
            match hit {
                Some(j) => {
                    after[j as usize] = after[j as usize].max(e - s);
                    attached += 1;
                }
                None => lost += 1,
            }
        }
        let (ref_words, ref_marks) = labelled(reference);
        let gold = gold_marks(&recognized, &ref_words, &ref_marks);
        let mut row = format!("{id}\t{}\t", recognized.join(" "));
        for (i, p) in after.iter().enumerate() {
            let _ = write!(row, "{}{p:.2}", if i > 0 { " " } else { "" });
        }
        row.push('\t');
        for (i, g) in gold.iter().enumerate() {
            if i > 0 {
                row.push(' ');
            }
            row.push(*g);
        }
        writeln!(out, "{row}").map_err(|e| e.to_string())?;
        used += 1;
    }
    eprintln!("{used} clips, {skipped} skipped, {attached} pauses attached, {lost} not attached");
    Ok(())
}

/// `segment-clips`: the same lines as `pause-clips`, with the pauses the
/// service itself reports: the gap between one segment of a result and the
/// next (`gtscribe bench --segments`), on the last word of the earlier
/// segment. Unlike pauses heard in the audio these are there at any
/// sending speed, and need no partial timing.
///
/// References are LibriSpeech-PC manifest lines (`audio_filepath`, `text`).
pub fn segment_clips(args: &[String]) -> Result<(), String> {
    let [results, references] = args else {
        return Err(
            "usage: gtscribe-tools segment-clips <results.jsonl> <references.jsonl>".into(),
        );
    };
    let mut refs: HashMap<String, String> = HashMap::new();
    for line in crate::read(references)?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let rec = Json::parse(line).map_err(|e| format!("{references}: {e}"))?;
        if let (Some(audio), Some(text)) = (
            rec.get("audio_filepath").and_then(Json::str),
            rec.get("text").and_then(Json::str),
        ) {
            refs.insert(crate::stem(audio).to_string(), text.to_string());
        }
    }
    let (mut used, mut skipped, mut gaps) = (0, 0, 0);
    let mut out = std::io::stdout().lock();
    for line in crate::read(results)?
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let rec = Json::parse(line).map_err(|e| format!("{results}: {e}"))?;
        let id = rec.get("id").and_then(Json::str).unwrap_or("");
        let (Some(segments), Some(reference)) =
            (rec.get("segments").and_then(Json::arr), refs.get(id))
        else {
            skipped += 1;
            continue;
        };
        let (mut recognized, mut after): (Vec<String>, Vec<f64>) = (Vec::new(), Vec::new());
        for (i, segment) in segments.iter().enumerate() {
            let words = bare_words(segment.get("text").and_then(Json::str).unwrap_or(""));
            if words.is_empty() {
                continue;
            }
            after.extend(std::iter::repeat_n(0.0, words.len()));
            recognized.extend(words);
            let end = segment.get("end_s").and_then(Json::num);
            let next = segments
                .get(i + 1)
                .and_then(|n| n.get("start_s"))
                .and_then(Json::num);
            if let (Some(end), Some(next), Some(last)) = (end, next, after.last_mut()) {
                *last = (next - end).max(0.0);
                gaps += 1;
            }
        }
        if recognized.is_empty() {
            skipped += 1;
            continue;
        }
        let (ref_words, ref_marks) = labelled(reference);
        let gold = gold_marks(&recognized, &ref_words, &ref_marks);
        let pauses: Vec<String> = after.iter().map(|p| format!("{p:.2}")).collect();
        let marks: Vec<String> = gold.iter().map(char::to_string).collect();
        writeln!(
            out,
            "{id}\t{}\t{}\t{}",
            recognized.join(" "),
            pauses.join(" "),
            marks.join(" ")
        )
        .map_err(|e| e.to_string())?;
        used += 1;
    }
    eprintln!("{used} clips, {skipped} skipped, {gaps} gaps between segments");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn levels_are_per_20_ms_frame() {
        let mut pcm = Vec::new();
        for _ in 0..FRAME_SAMPLES {
            pcm.extend_from_slice(&1000_i16.to_le_bytes());
        }
        for _ in 0..FRAME_SAMPLES {
            pcm.extend_from_slice(&(-3_i16).to_le_bytes());
        }
        pcm.extend_from_slice(&[1, 2, 3]);
        assert_eq!(levels(&pcm), vec![1000, 3]);
    }

    #[test]
    fn marks_follow_the_reference() {
        let (w, m) = labelled("Well, \"yes!\" said Tom's friend — is it so? No.");
        assert_eq!(w, words("well yes said tom's friend is it so no"));
        assert_eq!(m, vec![',', '.', '_', '_', '_', '_', '_', '?', '.']);
        // A recognized word that differs still gets the mark at its place;
        // the last word always ends the utterance.
        let gold = gold_marks(&words("well yes said toms friend is it so"), &w, &m);
        assert_eq!(gold, vec![',', '.', '_', '_', '_', '_', '_', '.']);
    }

    #[test]
    fn pauses_are_quiet_runs_between_speech() {
        let mut rms = vec![20.0; 10];
        rms.extend(vec![2000.0; 10]);
        rms.extend(vec![20.0; 25]);
        rms.extend(vec![2000.0; 5]);
        rms.extend(vec![20.0; 10]);
        let found = pauses(&rms);
        assert_eq!(found.len(), 1);
        assert!(
            (found[0].0 - 0.4).abs() < 1e-9 && (found[0].1 - 0.9).abs() < 1e-9,
            "{found:?}"
        );
        assert_eq!(
            sample(&words("a b c d e f"), 3),
            sample(&words("a b c d e f"), 3)
        );
        assert_eq!(sample(&words("a b c"), 3), words("a b c"));
    }
}
