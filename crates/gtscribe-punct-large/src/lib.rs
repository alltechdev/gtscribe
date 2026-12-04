//! Optional large model: punctuation, capitalization and sentence splitting
//! in one pass, for devices and servers with memory to spare.
//!
//! Runs the Apache-2.0 model `1-800-BAD-CODE/punctuation_fullstop_truecase_english`
//! (a 6-layer transformer, about 200 MB) with a pure-Rust runtime. The model
//! files are not bundled; download `punct_cap_seg_en.onnx` and
//! `spe_32k_lc_en.model` and pass their paths to [`LargeModel::load`].
//!
//! The small model in `gtscribe-punct` is the default everywhere; use this
//! one only where its size is acceptable.

mod spm;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tract_onnx::prelude::*;

/// Longest input the model was trained on, in tokens, including the two
/// boundary tokens.
const MAX_TOKENS: usize = 256;
/// Punctuation classes after a token, in the model's order.
const POST: [&str; 5] = ["", "<ACRONYM>", ".", ",", "?"];

type Plan = Arc<TypedRunnableModel>;

pub struct LargeModel {
    spm: spm::Spm,
    model: InferenceModel,
    /// One optimized plan per input length; building one takes ~0.1 s.
    plans: Mutex<HashMap<usize, Plan>>,
}

impl LargeModel {
    /// Load the ONNX model and its SentencePiece vocabulary.
    pub fn load(onnx: &std::path::Path, vocabulary: &std::path::Path) -> Result<LargeModel, String> {
        let bytes = std::fs::read(vocabulary).map_err(|e| format!("{}: {e}", vocabulary.display()))?;
        let spm = spm::Spm::load(&bytes)?;
        let model = tract_onnx::onnx().model_for_path(onnx).map_err(|e| format!("{}: {e}", onnx.display()))?;
        Ok(LargeModel { spm, model, plans: Mutex::new(HashMap::new()) })
    }

    fn plan(&self, tokens: usize) -> Result<Plan, String> {
        let mut plans = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = plans.get(&tokens) {
            return Ok(p.clone());
        }
        let plan = self
            .model
            .clone()
            .with_input_fact(0, InferenceFact::dt_shape(i64::datum_type(), tvec!(1, tokens)))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| e.to_string())?;
        // Lengths vary with every utterance; keep the cache bounded.
        if plans.len() >= 64 {
            plans.clear();
        }
        plans.insert(tokens, plan.clone());
        Ok(plan)
    }

    fn run(&self, pieces: &[(u32, String)], out: &mut String) -> Result<(), String> {
        let mut ids: Vec<i64> = Vec::with_capacity(pieces.len() + 2);
        ids.push(i64::from(self.spm.bos));
        ids.extend(pieces.iter().map(|p| i64::from(p.0)));
        ids.push(i64::from(self.spm.eos));
        let n = ids.len();
        let input: Tensor = tract_ndarray::Array2::from_shape_vec((1, n), ids).map_err(|e| e.to_string())?.into();
        let result = self.plan(n)?.run(tvec!(input.into())).map_err(|e| e.to_string())?;
        let post = result[1].to_plain_array_view::<i64>().map_err(|e| e.to_string())?;
        let cap = result[2].to_plain_array_view::<bool>().map_err(|e| e.to_string())?;
        let max_chars = cap.shape()[2];
        for (k, (_, piece)) in pieces.iter().enumerate() {
            let i = k + 1; // position 0 is the start token
            let label = POST.get(post[[0, i]] as usize).copied().unwrap_or("");
            for (j, c) in piece.chars().enumerate() {
                if c == '\u{2581}' {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    continue;
                }
                if j < max_chars && cap[[0, i, j]] {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                if label == "<ACRONYM>" {
                    out.push('.');
                }
            }
            if label != "<ACRONYM>" {
                out.push_str(label);
            }
        }
        Ok(())
    }

    /// Punctuate and capitalize unpunctuated text. Input is lower-cased
    /// first, as the model expects; long input is processed in pieces.
    pub fn punctuate(&self, text: &str) -> Result<String, String> {
        let lower = text.to_lowercase();
        let mut out = String::with_capacity(text.len() + 16);
        let mut batch: Vec<(u32, String)> = Vec::new();
        for word in lower.split_whitespace() {
            let pieces = self.spm.encode(word);
            if batch.len() + pieces.len() > MAX_TOKENS - 2 && !batch.is_empty() {
                self.run(&batch, &mut out)?;
                batch.clear();
            }
            batch.extend(pieces);
        }
        if !batch.is_empty() {
            self.run(&batch, &mut out)?;
        }
        Ok(out)
    }
}

/// The letters and digits of a text, lower-cased, with everything else
/// removed. Punctuating must leave this unchanged.
pub fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
