//! Text generation with a small quantized chat model (Qwen2.5 in GGUF form),
//! on the CPU with candle. Tokens stream out through a callback, which can
//! stop generation early.

use std::path::Path;

use candle_core::quantized::gguf_file;
use candle_core::{Device, Tensor};
use candle_transformers::generation::{LogitsProcessor, Sampling};

use crate::qwen2::ModelWeights;

use crate::download::{ModelKind, ModelSpec};
use tokenizers::Tokenizer;

use crate::error::{Error, Result};

/// How to sample. `temperature: None` always takes the likeliest token,
/// which suits short, factual answers (titles, tags).
#[derive(Debug, Clone, Copy)]
pub struct GenOptions {
    pub max_tokens: usize,
    pub temperature: Option<f64>,
    pub top_p: f64,
    pub repeat_penalty: f32,
    pub seed: u64,
}

impl Default for GenOptions {
    fn default() -> Self {
        Self {
            max_tokens: 200,
            temperature: None,
            top_p: 0.9,
            repeat_penalty: 1.1,
            seed: 42,
        }
    }
}

/// What a finished generation produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub text: String,
    pub prompt_tokens: usize,
    pub tokens: usize,
    /// True when the callback asked to stop before the model finished.
    pub stopped: bool,
    /// Time spent reading the prompt, and generating after that.
    pub prompt_seconds: f64,
    pub generate_seconds: f64,
}

impl Generated {
    /// Generation speed, not counting the prompt; `None` for very short
    /// answers, where the number would mostly be noise.
    pub fn tokens_per_second(&self) -> Option<f64> {
        (self.tokens >= 16 && self.generate_seconds > 0.0)
            .then(|| (self.tokens - 1) as f64 / self.generate_seconds)
    }
}

/// Tokens the repeat penalty looks back over.
const REPEAT_WINDOW: usize = 64;

pub struct Generator {
    model: ModelWeights,
    tokenizer: Tokenizer,
    stop_ids: Vec<u32>,
    device: Device,
}

impl Generator {
    /// Loads a writing model (one of [`crate::WRITING_MODELS`]) from its
    /// files, in `spec.files` order.
    pub fn load(spec: &ModelSpec, files: &[impl AsRef<Path>]) -> Result<Self> {
        let device = Device::Cpu;
        let (ModelKind::QwenGguf, [weights, tokenizer]) = (spec.kind, files) else {
            return Err(Error::BadModel(format!(
                "{} is not a writing model, or files are missing ({} given)",
                spec.name,
                files.len()
            )));
        };
        let mut file = std::fs::File::open(weights)?;
        let content = gguf_file::Content::read(&mut file)
            .map_err(|e| Error::BadModel(format!("GGUF: {e}")))?;
        let model = ModelWeights::from_gguf(content, &mut file, &device)?;
        let tokenizer =
            Tokenizer::from_file(tokenizer).map_err(|e| Error::Tokenizer(e.to_string()))?;
        let stop_ids: Vec<u32> = ["<|im_end|>", "<|endoftext|>"]
            .iter()
            .filter_map(|t| tokenizer.token_to_id(t))
            .collect();
        if stop_ids.is_empty() {
            return Err(Error::BadModel("tokenizer has no end-of-turn token".into()));
        }
        Ok(Self {
            model,
            tokenizer,
            stop_ids,
            device,
        })
    }

    /// Number of tokens `text` takes.
    pub fn count_tokens(&self, text: &str) -> Result<usize> {
        Ok(self.encode(text)?.len())
    }

    /// The longest prefix of `text` that fits in `max_tokens`, cut at a
    /// token boundary.
    pub fn truncate<'a>(&self, text: &'a str, max_tokens: usize) -> Result<&'a str> {
        let enc = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| Error::Tokenizer(e.to_string()))?;
        if enc.len() <= max_tokens || max_tokens == 0 {
            return Ok(if max_tokens == 0 { "" } else { text });
        }
        let end = enc.get_offsets()[max_tokens - 1].1;
        Ok(text.get(..end).unwrap_or(text))
    }

    /// Runs one chat turn. `on_text` receives each new piece of text as it
    /// is produced; returning `false` stops generation.
    pub fn chat(
        &mut self,
        system: &str,
        user: &str,
        opts: &GenOptions,
        mut on_text: impl FnMut(&str) -> bool,
    ) -> Result<Generated> {
        let prompt = format!(
            "<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n"
        );
        let prompt_ids = self.encode(&prompt)?;
        let sampling = match opts.temperature {
            Some(t) if t > 0.0 => Sampling::TopP {
                p: opts.top_p,
                temperature: t,
            },
            _ => Sampling::ArgMax,
        };
        // Leave the answer room inside the model's context.
        let room = self.model.context().saturating_sub(prompt_ids.len());
        if room == 0 {
            return Err(Error::BadModel(format!(
                "the prompt is too long ({} tokens, at most {})",
                prompt_ids.len(),
                self.model.context()
            )));
        }
        let max_tokens = opts.max_tokens.min(room);
        let mut sampler = LogitsProcessor::from_sampling(opts.seed, sampling);
        self.model.clear_kv_cache();

        let mut all = prompt_ids.clone();
        let mut out: Vec<u32> = Vec::new();
        let mut shown = String::new();
        let mut stopped = false;
        let mut input = Tensor::new(prompt_ids.as_slice(), &self.device)?.unsqueeze(0)?;
        let mut pos = 0;
        let started = std::time::Instant::now();
        let mut first_token: Option<std::time::Instant> = None;
        while out.len() < max_tokens {
            let logits = self.model.forward(&input, pos)?.squeeze(0)?;
            pos += input.dim(1)?;
            first_token.get_or_insert_with(std::time::Instant::now);
            let logits = if opts.repeat_penalty == 1.0 {
                logits
            } else {
                let start = all.len().saturating_sub(REPEAT_WINDOW);
                candle_transformers::utils::apply_repeat_penalty(
                    &logits,
                    opts.repeat_penalty,
                    &all[start..],
                )?
            };
            let next = sampler.sample(&logits)?;
            if self.stop_ids.contains(&next) {
                break;
            }
            out.push(next);
            all.push(next);

            // Decode everything so far and emit only the new part, so that
            // characters split across tokens come out whole.
            let text = self
                .tokenizer
                .decode(&out, true)
                .map_err(|e| Error::Tokenizer(e.to_string()))?;
            if text.len() > shown.len() && !text.ends_with('\u{FFFD}') {
                let piece = text.get(shown.len()..).unwrap_or_default();
                let keep_going = on_text(piece);
                shown = text;
                if !keep_going {
                    stopped = true;
                    break;
                }
            }
            input = Tensor::new(&[next], &self.device)?.unsqueeze(0)?;
        }
        let text = self
            .tokenizer
            .decode(&out, true)
            .map_err(|e| Error::Tokenizer(e.to_string()))?;
        let first = first_token.unwrap_or(started);
        Ok(Generated {
            prompt_seconds: (first - started).as_secs_f64(),
            generate_seconds: first.elapsed().as_secs_f64(),
            text,
            prompt_tokens: prompt_ids.len(),
            tokens: out.len(),
            stopped,
        })
    }

    fn encode(&self, text: &str) -> Result<Vec<u32>> {
        Ok(self
            .tokenizer
            .encode(text, false)
            .map_err(|e| Error::Tokenizer(e.to_string()))?
            .get_ids()
            .to_vec())
    }
}
