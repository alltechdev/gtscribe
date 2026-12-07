//! Measure pauses in live speech as a punctuation signal.
//!
//! usage: pauses <clips.tsv> [min end_per_second end_below comma_per_second comma_below [end_from end_cap [cap]]] [--model FILE] [--other-language] [--comma-lean X] [--end-bias X] [--fit-all] [--show]
//!
//! Each line: id, the recognizer's words, the silence in seconds after each
//! word, and the reference mark after each word (`_` none, `,` `.` `?`),
//! the last three as space-separated lists of the same length; and, if
//! there is a fifth column, what the voice says at each pause besides its
//! length (`Model::predict_cued_from`). The lines
//! come from live sessions (`gtscribe-tools pause-clips`). Weights are fitted on
//! the clips at even positions and scored on the others; given on the
//! command line, they are only scored. Several files separated by commas
//! are fitted together, each counting the same whatever its size, and
//! scored one by one.
use gtscribe_punct::{english, Mark, Model, PauseWeights};

#[path = "common/mod.rs"]
mod common;
use common::{score, Stats, Utterance};

struct Clip {
    words: Vec<String>,
    pauses: Vec<f32>,
    gold: Vec<Mark>,
    /// Optional fifth column: what the voice says at each pause besides
    /// its length, in logits (positive: a sentence end).
    cues: Vec<f32>,
    /// Optional sixth column: 1 where another model puts a comma; added
    /// where this one puts no mark.
    hints: Vec<bool>,
}

fn parse(line: &str) -> Option<Clip> {
    let f: Vec<&str> = line.split('\t').collect();
    if !(4..=6).contains(&f.len()) {
        return None;
    }
    let cues: Vec<f32> = match f.get(4) {
        Some(c) => c
            .split(' ')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?,
        None => Vec::new(),
    };
    let hints: Vec<bool> = f
        .get(5)
        .map(|h| h.split(' ').map(|x| x == "1").collect())
        .unwrap_or_default();
    let words: Vec<String> = f[1].split(' ').map(str::to_owned).collect();
    let pauses: Vec<f32> = f[2]
        .split(' ')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let gold: Vec<Mark> = f[3]
        .split(' ')
        .map(|m| match m {
            "," => Some(Mark::Comma),
            "." => Some(Mark::Period),
            "?" => Some(Mark::Question),
            "_" => Some(Mark::None),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (words.len() == pauses.len() && words.len() == gold.len() && !words.is_empty()).then_some(
        Clip {
            words,
            pauses,
            gold,
            cues,
            hints,
        },
    )
}

fn run(model: &Model, clips: &[&Clip], timed: bool) -> Stats {
    let test: Vec<Utterance> = clips
        .iter()
        .map(|c| (c.words.clone(), c.gold.clone()))
        .collect();
    let predicted: Vec<Vec<Mark>> = clips
        .iter()
        .map(|c| {
            let refs: Vec<&str> = c.words.iter().map(String::as_str).collect();
            let mut marks = if timed {
                model.predict_cued_from(&refs, Some(&c.pauses[..]), &c.cues, 0)
            } else {
                model.predict_timed(&refs, None)
            };
            let last = marks.len().saturating_sub(1);
            for (i, m) in marks.iter_mut().enumerate().take(last) {
                if c.hints.get(i) == Some(&true) && *m == Mark::None {
                    *m = Mark::Comma;
                }
            }
            marks
        })
        .collect();
    score(&test, &predicted)
}

fn objective(s: &Stats) -> f64 {
    s.prf(4).2 + s.prf(1).2
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `--other-language`: without the rules written for English.
    let other_language = match args.iter().position(|a| a == "--other-language") {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    };
    // `--show`: print every clip as punctuated with its pauses.
    let show = match args.iter().position(|a| a == "--show") {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    };
    // `--model FILE` scores another model than the built-in one.
    let other = args.iter().position(|a| a == "--model").map(|i| {
        let path = args.remove(i + 1);
        args.remove(i);
        Model::from_bytes(&std::fs::read(path).expect("read model")).expect("a punctuation model")
    });
    let sets: Vec<(String, Vec<Clip>)> = args[0]
        .split(',')
        .map(|path| {
            let text = std::fs::read_to_string(path).expect("read clips");
            (path.to_owned(), text.lines().filter_map(parse).collect())
        })
        .collect();
    let clips: Vec<&Clip> = sets.iter().flat_map(|(_, c)| c.iter()).collect();
    let fits: Vec<Vec<&Clip>> = sets
        .iter()
        .map(|(_, c)| c.iter().step_by(2).collect())
        .collect();
    let mut model = other.unwrap_or_else(english);
    model.options.english_rules = !other_language;
    if let Some(i) = args.iter().position(|a| a == "--end-bias") {
        model.options.timed_end_bias = args[i + 1].parse().expect("--end-bias <number>");
        args.drain(i..=i + 1);
    }
    if let Some(i) = args.iter().position(|a| a == "--comma-lean") {
        model.options.comma_lean = args[i + 1].parse().expect("--comma-lean <number>");
        args.drain(i..=i + 1);
    }
    println!(
        "{} clips, {} words",
        clips.len(),
        clips.iter().map(|c| c.words.len()).sum::<usize>()
    );

    // How often each mark follows a pause of each length.
    let bins = [0.0f32, 0.1, 0.2, 0.3, 0.5, 0.8, f32::INFINITY];
    println!(
        "{:<12} {:>7} {:>7} {:>7} {:>7}",
        "pause s", "words", "end %", "comma %", "none %"
    );
    for w in bins.windows(2) {
        let mut n = [0u64; 4];
        for c in &clips {
            for (p, g) in c.pauses.iter().zip(&c.gold).take(c.words.len() - 1) {
                if *p >= w[0] && *p < w[1] {
                    n[*g as usize] += 1;
                }
            }
        }
        let total = n.iter().sum::<u64>().max(1) as f64;
        println!(
            "{:<12} {:>7} {:>6.1}% {:>6.1}% {:>6.1}%",
            format!("{:.1}-{:.1}", w[0], w[1]),
            n.iter().sum::<u64>(),
            100.0 * (n[2] + n[3]) as f64 / total,
            100.0 * n[1] as f64 / total,
            100.0 * n[0] as f64 / total
        );
    }

    let weights = if matches!(args.len(), 6 | 8 | 9) {
        let v: Vec<f32> = args[1..]
            .iter()
            .map(|a| a.parse().expect("number"))
            .collect();
        let default = PauseWeights::default();
        PauseWeights {
            min: v[0],
            end_per_second: v[1],
            end_below: v[2],
            comma_per_second: v[3],
            comma_below: v[4],
            // Optional: the range of pause lengths over which the sentence
            // end's share grows.
            end_from: v.get(5).copied().unwrap_or(v[0]),
            end_cap: v.get(6).copied().unwrap_or(default.cap),
            cap: v.get(7).copied().unwrap_or(default.cap),
        }
    } else {
        // Coordinate search on the fitting half.
        let mut best = PauseWeights::default();
        model.options.pause = best;
        let together = |model: &Model| {
            fits.iter()
                .map(|fit| objective(&run(model, fit, true)))
                .sum::<f64>()
                / fits.len() as f64
        };
        let mut best_score = together(&model);
        // `--fit-all`: the comma lean and the sentence end bias are fitted
        // too, so that models trained differently are compared each at
        // its best.
        let fit_all = args.iter().any(|a| a == "--fit-all");
        let grids: [&[f32]; 10] = [
            &[0.1, 0.15, 0.2, 0.25, 0.3, 0.4],
            &[0.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0],
            &[0.0, -0.5, -1.0, -1.5, -2.0, -3.0, -4.0],
            &[0.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0],
            &[0.0, -0.5, -1.0, -2.0, -3.0],
            &[0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.8],
            &[0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0],
            &[0.5, 0.75, 1.0, 1.5],
            &[-1.0, -0.5, 0.0, 0.5, 0.75, 1.0, 1.5, 2.0, 2.5, 3.0],
            &[-1.5, -1.0, -0.5, -0.25, 0.0, 0.25, 0.5, 1.0],
        ];
        for _round in 0..3 {
            for (k, grid) in grids.iter().enumerate() {
                if k >= 8 && !fit_all {
                    continue;
                }
                for &v in grid.iter() {
                    if k >= 8 {
                        let keep = (model.options.comma_lean, model.options.timed_end_bias);
                        if k == 8 {
                            model.options.comma_lean = v;
                        } else {
                            model.options.timed_end_bias = v;
                        }
                        model.options.pause = best;
                        let s = together(&model);
                        if s > best_score + 1e-9 {
                            best_score = s;
                        } else {
                            (model.options.comma_lean, model.options.timed_end_bias) = keep;
                        }
                        continue;
                    }
                    let mut w = best;
                    match k {
                        0 => w.min = v,
                        1 => w.end_per_second = v,
                        2 => w.end_below = v,
                        3 => w.comma_per_second = v,
                        4 => w.comma_below = v,
                        5 => w.end_from = v,
                        6 => w.end_cap = v,
                        _ => w.cap = v,
                    }
                    model.options.pause = w;
                    let s = together(&model);
                    if s > best_score + 1e-9 {
                        (best, best_score) = (w, s);
                    }
                }
            }
        }
        best
    };
    println!(
        "weights: {weights:?}, comma lean {}, end bias {}",
        model.options.comma_lean, model.options.timed_end_bias
    );
    model.options.pause = weights;
    if show {
        for clip in &clips {
            println!(
                "{}",
                model.punctuate_timed(&clip.words.join(" "), Some(&clip.pauses))
            );
        }
    }
    for (path, set) in &sets {
        if sets.len() > 1 {
            println!("{path}");
        }
        let all: Vec<&Clip> = set.iter().collect();
        let fit: Vec<&Clip> = set.iter().step_by(2).collect();
        let test: Vec<&Clip> = set.iter().skip(1).step_by(2).collect();
        for (name, part) in [
            ("held-out half", &test),
            ("fitting half", &fit),
            ("all", &all),
        ] {
            let text_only = run(&model, part, false);
            let timed = run(&model, part, true);
            println!("{name}:");
            println!("  text only   {}", text_only.summary());
            println!("  with pauses {}", timed.summary());
        }
    }
}
