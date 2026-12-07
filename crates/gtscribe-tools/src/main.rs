//! Data preparation and scoring for gtscribe's text models.
//!
//! ```text
//! gtscribe-tools case-words lower|lower-any|upper <min count> <min share> <text files...>
//! gtscribe-tools language-file <punctuation model> <lower-case words> <out>
//! gtscribe-tools pause-data <LibriSpeech-PC manifests dir> <LibriSpeech dir> <out dir> <count> [subset]
//! gtscribe-tools pause-levels <manifest.tsv>
//! gtscribe-tools pause-clips <results.jsonl> <manifest.tsv> <levels.jsonl> [lag seconds]
//! gtscribe-tools segment-clips <results.jsonl> <references.jsonl>
//! gtscribe-tools score-formatting <references.jsonl> <formatted.tsv> [more formatted.tsv ...]
//! gtscribe-tools tag-references <manifest.tsv>
//! ```

mod align;
mod case_words;
mod json;
mod pause;
mod score_formatting;
mod tag;

const USAGE: &str = "usage:
  gtscribe-tools case-words lower|lower-any|upper <min count> <min share> <text files...>
  gtscribe-tools language-file <punctuation model> <lower-case words> <out>
      Word lists for fixing the recognizer's capitals, on stdout.
  gtscribe-tools pause-data <LibriSpeech-PC manifests dir> <LibriSpeech dir> <out dir> <count> [subset]
      Pick utterances with punctuated references (of the subset, test-clean
      by default), convert them to PCM (needs ffmpeg) and record the level
      of every 20 ms frame.
  gtscribe-tools pause-levels <manifest.tsv>
      The level of every 20 ms frame of each recording in a manifest of
      your own (id, PCM file, punctuated reference), on stdout: what
      pause-clips needs for recordings that pause-data did not prepare.
  gtscribe-tools pause-clips <results.jsonl> <manifest.tsv> <levels.jsonl> [lag seconds] [reach]
      Words, the silence after each and the reference mark after each, for
      the punctuation crate's `pauses` example. With `reach`, pauses are
      placed by how far into the audio each partial reaches, not by when
      it arrived.
  gtscribe-tools segment-clips <results.jsonl> <references.jsonl>
      The same lines from the pauses the service reports between segments
      (`gtscribe bench --segments`).
  gtscribe-tools score-formatting <references.jsonl> <formatted.tsv> [more formatted.tsv ...]
      Capitals and punctuation of formatted transcripts against references.
  gtscribe-tools tag-references <manifest.tsv>
      The manifest with a fourth column saying whether the reference has
      numbers, names, both or neither (for `gtscribe score --by tag`).";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    let result = match args.first().map(String::as_str) {
        Some("case-words") => case_words::run(rest),
        Some("language-file") => case_words::language_file(rest),
        Some("pause-data") => pause::prepare(rest),
        Some("pause-levels") => pause::manifest_levels(rest),
        Some("pause-clips") => pause::clips(rest),
        Some("segment-clips") => pause::segment_clips(rest),
        Some("score-formatting") => score_formatting::run(rest),
        Some("tag-references") => tag::run(rest),
        _ => Err(USAGE.to_string()),
    };
    if let Err(message) = result {
        eprintln!("{message}");
        std::process::exit(2);
    }
}

/// Read a file as text, naming it in the error.
pub fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

/// File name without directory and extension.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}
