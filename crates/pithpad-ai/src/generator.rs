//! Text generation with a small chat model (Qwen2.5 in GGUF form; Qwen3,
//! LFM2 and Pleias-RAG being compared), on the CPU with candle. Tokens stream out through a callback, which can
//! stop generation early.

use std::path::Path;

use candle_core::quantized::gguf_file;
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::generation::{LogitsProcessor, Sampling};
use candle_transformers::models::{llama, quantized_lfm2, quantized_qwen3};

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

/// The model itself, by architecture.
enum Backend {
    Qwen2(ModelWeights),
    Qwen3(Box<quantized_qwen3::ModelWeights>, usize),
    Lfm2(Box<quantized_lfm2::ModelWeights>, usize),
    Llama(Box<llama::Llama>, llama::Config, Option<llama::Cache>),
}

impl Backend {
    /// Tokens the model can see at once.
    fn context(&self) -> usize {
        match self {
            Backend::Qwen2(m) => m.context(),
            Backend::Qwen3(_, n) | Backend::Lfm2(_, n) => *n,
            Backend::Llama(_, c, _) => c.max_position_embeddings,
        }
    }

    /// Forgets the previous prompt.
    fn reset(&mut self, device: &Device) -> Result<()> {
        match self {
            Backend::Qwen2(m) => m.clear_kv_cache(),
            Backend::Qwen3(m, _) => m.clear_kv_cache(),
            // Starting again at position 0 replaces its caches.
            Backend::Lfm2(..) => {}
            Backend::Llama(_, c, cache) => {
                *cache = Some(llama::Cache::new(true, DType::F32, c, device)?)
            }
        }
        Ok(())
    }

    /// The next-token logits after `input`, as one vector.
    fn forward(&mut self, input: &Tensor, pos: usize) -> Result<Tensor> {
        let logits = match self {
            Backend::Qwen2(m) => m.forward(input, pos)?,
            Backend::Qwen3(m, _) => m.forward(input, pos)?,
            Backend::Lfm2(m, _) => m.forward(input, pos)?,
            Backend::Llama(m, _, cache) => {
                let cache = cache.as_mut().expect("reset before forward");
                m.forward(input, pos, cache)?
            }
        };
        Ok(match logits.rank() {
            3 => logits.i((0, logits.dim(1)? - 1))?,
            2 => logits.squeeze(0)?,
            _ => logits,
        })
    }
}

pub struct Generator {
    model: Backend,
    kind: ModelKind,
    tokenizer: Tokenizer,
    stop_ids: Vec<u32>,
    /// For Pleias-RAG: the answer starts after this token, so the
    /// reasoning before it is neither shown nor returned.
    answer_start: Option<u32>,
    device: Device,
}

impl Generator {
    /// Loads a writing model (one of [`crate::WRITING_MODELS`]) from its
    /// files, in `spec.files` order.
    pub fn load(spec: &ModelSpec, files: &[impl AsRef<Path>]) -> Result<Self> {
        let device = Device::Cpu;
        let missing = || {
            Error::BadModel(format!(
                "{} is not a writing model, or files are missing ({} given)",
                spec.name,
                files.len()
            ))
        };
        let gguf = |path: &Path| -> Result<(gguf_file::Content, std::fs::File)> {
            let mut file = std::fs::File::open(path)?;
            let content = gguf_file::Content::read(&mut file)
                .map_err(|e| Error::BadModel(format!("GGUF: {e}")))?;
            Ok((content, file))
        };
        let context = |c: &gguf_file::Content, key: &str| -> usize {
            c.metadata
                .get(key)
                .and_then(|v| v.to_u32().ok())
                .map_or(4096, |n| n as usize)
        };
        let (model, tokenizer) = match (spec.kind, files) {
            (ModelKind::QwenGguf, [weights, tokenizer]) => {
                let (content, mut file) = gguf(weights.as_ref())?;
                let m = ModelWeights::from_gguf(content, &mut file, &device)?;
                (Backend::Qwen2(m), tokenizer.as_ref())
            }
            (ModelKind::Qwen3Gguf, [weights, tokenizer]) => {
                let (content, mut file) = gguf(weights.as_ref())?;
                let n = context(&content, "qwen3.context_length");
                let m = quantized_qwen3::ModelWeights::from_gguf(content, &mut file, &device)?;
                (Backend::Qwen3(Box::new(m), n), tokenizer.as_ref())
            }
            (ModelKind::Lfm2Gguf, [weights, tokenizer]) => {
                let (content, mut file) = gguf(weights.as_ref())?;
                let n = context(&content, "lfm2.context_length");
                let m = quantized_lfm2::ModelWeights::from_gguf(content, &mut file, &device)?;
                (Backend::Lfm2(Box::new(m), n), tokenizer.as_ref())
            }
            (ModelKind::PleiasRag, [config, tokenizer, weights]) => {
                let config: llama::LlamaConfig = serde_json::from_slice(&std::fs::read(config)?)
                    .map_err(|e| Error::BadModel(format!("config.json: {e}")))?;
                let config = config.into_config(false);
                let vb = unsafe {
                    VarBuilder::from_mmaped_safetensors(&[weights.as_ref()], DType::F32, &device)?
                };
                let m = llama::Llama::load(vb, &config)?;
                (
                    Backend::Llama(Box::new(m), config, None),
                    tokenizer.as_ref(),
                )
            }
            _ => return Err(missing()),
        };
        let tokenizer =
            Tokenizer::from_file(tokenizer).map_err(|e| Error::Tokenizer(e.to_string()))?;
        let stops: &[&str] = match spec.kind {
            ModelKind::PleiasRag => &["<|end_of_text|>", "<|answer_end|>"],
            _ => &["<|im_end|>", "<|endoftext|>"],
        };
        let mut stop_ids: Vec<u32> = stops
            .iter()
            .filter_map(|t| tokenizer.token_to_id(t))
            .collect();
        if spec.kind == ModelKind::PleiasRag {
            stop_ids.push(2); // eos_token_id in its config
        }
        if stop_ids.is_empty() {
            return Err(Error::BadModel("tokenizer has no end-of-turn token".into()));
        }
        let answer_start = (spec.kind == ModelKind::PleiasRag)
            .then(|| tokenizer.token_to_id("<|answer_start|>"))
            .flatten();
        Ok(Self {
            model,
            kind: spec.kind,
            tokenizer,
            stop_ids,
            answer_start,
            device,
        })
    }

    /// True for a model that takes Pleias-RAG's prompt instead of a chat.
    pub fn is_pleias_rag(&self) -> bool {
        self.kind == ModelKind::PleiasRag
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
        on_text: impl FnMut(&str) -> bool,
    ) -> Result<Generated> {
        let chatml = format!(
            "<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n"
        );
        let prompt = match self.kind {
            // An empty thinking block is how Qwen3's own template turns
            // thinking off.
            ModelKind::Qwen3Gguf => format!("{chatml}<think>\n\n</think>\n\n"),
            ModelKind::Lfm2Gguf => format!("<|startoftext|>{chatml}"),
            ModelKind::PleiasRag => {
                format!("<|query_start|>{system}\n\n{user}<|query_end|>\n<|language_start|>\n")
            }
            _ => chatml,
        };
        self.complete(&prompt, opts, on_text)
    }

    /// Continues `prompt` as written, special tokens included: for a model
    /// with its own prompt format (Pleias-RAG; see `ask`).
    pub fn complete(
        &mut self,
        prompt: &str,
        opts: &GenOptions,
        mut on_text: impl FnMut(&str) -> bool,
    ) -> Result<Generated> {
        let prompt_ids = self.encode(prompt)?;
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
        self.model.reset(&self.device)?;
        // Before the answer starts (Pleias-RAG), tokens are generated but
        // not shown; `answer` is where they start counting.
        let mut answer = if self.answer_start.is_some() {
            None
        } else {
            Some(0)
        };

        let mut all = prompt_ids.clone();
        let mut out: Vec<u32> = Vec::new();
        let mut shown = String::new();
        let mut stopped = false;
        let mut input = Tensor::new(prompt_ids.as_slice(), &self.device)?.unsqueeze(0)?;
        let mut pos = 0;
        let started = std::time::Instant::now();
        let mut first_token: Option<std::time::Instant> = None;
        while out.len() < max_tokens {
            let logits = self.model.forward(&input, pos)?;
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
            if answer.is_none() {
                if Some(next) == self.answer_start {
                    answer = Some(out.len());
                }
                input = Tensor::new(&[next], &self.device)?.unsqueeze(0)?;
                continue;
            }
            let from = answer.unwrap_or(0);

            // Decode everything so far and emit only the new part, so that
            // characters split across tokens come out whole.
            let text = self
                .tokenizer
                .decode(&out[from..], true)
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
        // No answer section at all: the whole output is all there is.
        let text = self
            .tokenizer
            .decode(&out[answer.unwrap_or(0)..], true)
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
        // Pleias-RAG expects its tokenizer's start token, as its library adds.
        let special = self.kind == ModelKind::PleiasRag;
        Ok(self
            .tokenizer
            .encode(text, special)
            .map_err(|e| Error::Tokenizer(e.to_string()))?
            .get_ids()
            .to_vec())
    }
}
