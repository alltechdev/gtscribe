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

use std::sync::Arc;
use tract_onnx::prelude::*;

/// Longest input the model was trained on, in tokens, including the two
/// boundary tokens.
const MAX_TOKENS: usize = 256;
/// Punctuation classes after a token, in the model's order.
const POST: [&str; 5] = ["", "<ACRONYM>", ".", ",", "?"];

type Plan = Arc<TypedRunnableModel>;

pub struct LargeModel {
    spm: spm::Spm,
    backend: Backend,
    /// Punctuation classes after a token, in the model's order.
    post: Vec<String>,
    /// Start and end token ids, where the vocabulary file's own are not the
    /// model's (the 47-language model: 0 and 2).
    ends: Option<(u32, u32)>,
}

enum Backend {
    /// One plan for every length: the input's length is a symbol, so the
    /// weights are held once (a plan per length held a copy each, 5.5 GB
    /// after a few dozen lengths).
    Tract(Plan),
    /// ONNX Runtime on an NVIDIA GPU (feature `gpu`), for labelling
    /// training text in bulk.
    #[cfg(feature = "gpu")]
    Gpu(ort::environment::Environment, std::sync::Mutex<ort::session::Session>),
}

/// What the model says about each token of a batch of equally long inputs:
/// the class after it, and per character whether it is a capital.
struct Labels {
    post: Vec<i64>,
    cap: Vec<bool>,
    length: usize,
    max_chars: usize,
}

impl LargeModel {
    /// Load the ONNX model and its SentencePiece vocabulary.
    pub fn load(onnx: &std::path::Path, vocabulary: &std::path::Path) -> Result<LargeModel, String> {
        let spm = Self::vocabulary(vocabulary)?;
        let model = tract_onnx::onnx().model_for_path(onnx).map_err(|e| format!("{}: {e}", onnx.display()))?;
        let length = model.sym("S");
        let plan = model
            .with_input_fact(
                0,
                InferenceFact::dt_shape(i64::datum_type(), tvec!(1.to_dim(), length.to_dim())),
            )
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| e.to_string())?;
        Ok(Self::with_backend(spm, Backend::Tract(plan)))
    }

    /// Load it to run on the GPU through ONNX Runtime with CUDA; fails if
    /// there is no usable GPU.
    #[cfg(feature = "gpu")]
    pub fn load_gpu(onnx: &std::path::Path, vocabulary: &std::path::Path) -> Result<LargeModel, String> {
        let spm = Self::vocabulary(vocabulary)?;
        let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", onnx.display());
        let env = ort::init()
            .with_execution_providers([ort::ep::CUDA::default().build().error_on_failure()])
            .build()
            .map_err(|e| failed(&e))?;
        let session = ort::session::Session::builder(&env)
            .map_err(|e| failed(&e))?
            .commit_from_file(onnx)
            .map_err(|e| failed(&e))?;
        Ok(Self::with_backend(spm, Backend::Gpu(env, std::sync::Mutex::new(session))))
    }

    fn vocabulary(path: &std::path::Path) -> Result<spm::Spm, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        spm::Spm::load(&bytes)
    }

    fn with_backend(spm: spm::Spm, backend: Backend) -> LargeModel {
        LargeModel { spm, backend, post: POST.iter().map(|&p| p.to_owned()).collect(), ends: None }
    }

    /// Take the classes after a token from the model's `config.yaml`
    /// (`post_labels`), for models of the same kind with other marks, such
    /// as the 47-language `xlm-roberta_punctuation_fullstop_truecase`.
    pub fn with_config(mut self, config: &std::path::Path) -> Result<LargeModel, String> {
        let text = std::fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
        let list = text
            .split_once("post_labels:")
            .and_then(|(_, rest)| rest.split_once('[').and_then(|(_, rest)| rest.split_once(']')))
            .ok_or("config has no post_labels list")?
            .0;
        // Every other piece between quotes is a label (one of them is ",").
        self.post = list
            .split('"')
            .skip(1)
            .step_by(2)
            .map(|l| if l == "<NULL>" { String::new() } else { l.to_owned() })
            .collect();
        // Its vocabulary was renumbered to match XLM-R's: <s> 0, </s> 2.
        if text.contains("languages:") {
            self.ends = Some((0, 2));
        }
        Ok(self)
    }

    /// Run the model on `batch` inputs of the same number of pieces.
    fn infer(&self, inputs: &[&[(u32, String)]]) -> Result<Labels, String> {
        let (bos, eos) = self.ends.unwrap_or((self.spm.bos, self.spm.eos));
        let length = inputs[0].len() + 2;
        let mut ids: Vec<i64> = Vec::with_capacity(inputs.len() * length);
        for pieces in inputs {
            ids.push(i64::from(bos));
            ids.extend(pieces.iter().map(|p| i64::from(p.0)));
            ids.push(i64::from(eos));
        }
        match &self.backend {
            Backend::Tract(plan) => {
                let mut labels = Labels { post: Vec::new(), cap: Vec::new(), length, max_chars: 0 };
                for row in ids.chunks(length) {
                    let input: Tensor = tract_ndarray::Array2::from_shape_vec((1, length), row.to_vec())
                        .map_err(|e| e.to_string())?
                        .into();
                    let result = plan.run(tvec!(input.into())).map_err(|e| e.to_string())?;
                    let post = result[1].to_plain_array_view::<i64>().map_err(|e| e.to_string())?;
                    let cap = result[2].to_plain_array_view::<bool>().map_err(|e| e.to_string())?;
                    labels.max_chars = cap.shape()[2];
                    labels.post.extend(post.iter());
                    labels.cap.extend(cap.iter());
                }
                Ok(labels)
            }
            #[cfg(feature = "gpu")]
            Backend::Gpu(_, session) => {
                let input = ort::value::Tensor::from_array(([inputs.len(), length], ids)).map_err(|e| e.to_string())?;
                let mut session = session.lock().unwrap_or_else(|e| e.into_inner());
                let out = session.run(ort::inputs![input]).map_err(|e| e.to_string())?;
                let (_, post) = out[1].try_extract_tensor::<i64>().map_err(|e| e.to_string())?;
                let (shape, cap) = out[2].try_extract_tensor::<bool>().map_err(|e| e.to_string())?;
                Ok(Labels { post: post.to_vec(), cap: cap.to_vec(), length, max_chars: shape[2] as usize })
            }
        }
    }

    /// Write the `row`th input of a batch with its labels after `out`.
    fn write(&self, pieces: &[(u32, String)], labels: &Labels, row: usize, out: &mut String) {
        for (k, (_, piece)) in pieces.iter().enumerate() {
            let i = row * labels.length + k + 1; // position 0 is the start token
            let label = self.post.get(labels.post[i] as usize).map_or("", String::as_str);
            for (j, c) in piece.chars().enumerate() {
                if c == '\u{2581}' {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    continue;
                }
                if j < labels.max_chars && labels.cap[i * labels.max_chars + j] {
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
    }

    /// The pieces of a text, in runs short enough for the model.
    fn chunks(&self, text: &str) -> Vec<Vec<(u32, String)>> {
        let mut chunks = vec![Vec::new()];
        for word in text.to_lowercase().split_whitespace() {
            let pieces = self.spm.encode(word);
            let last = chunks.last_mut().expect("one chunk");
            if last.len() + pieces.len() > MAX_TOKENS - 2 && !last.is_empty() {
                chunks.push(pieces);
            } else {
                last.extend(pieces);
            }
        }
        chunks.retain(|c| !c.is_empty());
        // A single "word" longer than the model takes (a long URL or
        // number) is cut wherever it has to be.
        chunks
            .into_iter()
            .flat_map(|c| {
                if c.len() <= MAX_TOKENS - 2 {
                    return vec![c];
                }
                c.chunks(MAX_TOKENS - 2).map(<[_]>::to_vec).collect()
            })
            .collect()
    }

    /// Punctuate and capitalize unpunctuated text. Input is lower-cased
    /// first, as the model expects; long input is processed in pieces.
    pub fn punctuate(&self, text: &str) -> Result<String, String> {
        let mut out = String::with_capacity(text.len() + 16);
        for chunk in self.chunks(text) {
            let labels = self.infer(&[&chunk])?;
            self.write(&chunk, &labels, 0, &mut out);
        }
        Ok(out)
    }

    /// [`punctuate`](Self::punctuate) for many texts at once: inputs of the
    /// same length go through the model together (on the GPU, up to
    /// `batch` at a time), which is much faster there.
    pub fn punctuate_all(&self, texts: &[String], batch: usize) -> Result<Vec<String>, String> {
        let mut out = vec![String::new(); texts.len()];
        let chunked: Vec<Vec<Vec<(u32, String)>>> = texts.iter().map(|t| self.chunks(t)).collect();
        // Texts of one chunk, by length; longer ones one at a time.
        let mut by_length: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for (t, chunks) in chunked.iter().enumerate() {
            if chunks.len() == 1 {
                by_length.entry(chunks[0].len()).or_default().push(t);
            } else {
                for chunk in chunks {
                    let labels = self.infer(&[chunk])?;
                    self.write(chunk, &labels, 0, &mut out[t]);
                }
            }
        }
        for group in by_length.values() {
            for part in group.chunks(batch.max(1)) {
                let inputs: Vec<&[(u32, String)]> = part.iter().map(|&t| &chunked[t][0][..]).collect();
                let labels = self.infer(&inputs)?;
                for (row, &t) in part.iter().enumerate() {
                    self.write(&chunked[t][0], &labels, row, &mut out[t]);
                }
            }
        }
        Ok(out)
    }
}

/// The letters and digits of a text, lower-cased, with everything else
/// removed. Punctuating must leave this unchanged.
pub fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
