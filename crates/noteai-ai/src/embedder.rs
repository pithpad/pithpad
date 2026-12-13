//! Sentence embeddings with candle: BERT forward pass, mean pooling over the
//! real tokens, then L2 normalisation, so a dot product is cosine similarity.

use std::path::Path;

use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config, DTYPE};
use tokenizers::Tokenizer;

use crate::chunking::sentence_chunks;
use crate::download::{ModelKind, ModelSpec};
use crate::error::{Error, Result};

/// Word pieces in the whole-note chunk and in a query, not counting [CLS]
/// and [SEP]. MiniLM was trained on 256-token inputs.
const WINDOW: usize = 254;
/// Sentence chunks per note. Past this (roughly 2,500 words) the rest of a
/// long note is only covered by keyword search.
const MAX_SENTENCE_CHUNKS: usize = 64;

/// One embedded piece of a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// Byte range of the chunk in the text that was embedded.
    pub start: usize,
    pub end: usize,
    /// Unit-length vector.
    pub vector: Vec<f32>,
}

pub struct Embedder {
    model: BertModel,
    tokenizer: Tokenizer,
    device: Device,
    cls: u32,
    sep: u32,
    pad: u32,
    dims: usize,
    /// Tokens put before every query / document (e5's "query: ").
    query_prefix: Vec<u32>,
    passage_prefix: Vec<u32>,
}

impl Embedder {
    /// Loads an embedding model (such as [`crate::MINILM`]) from its files,
    /// in `spec.files` order: config.json, tokenizer.json, model.safetensors.
    pub fn load(spec: &ModelSpec, files: &[impl AsRef<Path>]) -> Result<Self> {
        let ModelKind::Embedding(es) = spec.kind else {
            return Err(Error::BadModel(format!(
                "{} is not an embedding model",
                spec.name
            )));
        };
        let [config, tokenizer, weights] = files else {
            return Err(Error::BadModel(format!(
                "expected 3 files, got {}",
                files.len()
            )));
        };
        let config: Config = serde_json::from_str(&std::fs::read_to_string(config)?)
            .map_err(|e| Error::BadModel(format!("config.json: {e}")))?;
        let dims = config.hidden_size;
        let device = Device::Cpu;
        // SAFETY: the weights file is memory-mapped read-only and owned by
        // this app; it is not modified while the model is loaded.
        let vb =
            unsafe { VarBuilder::from_mmaped_safetensors(&[weights.as_ref()], DTYPE, &device)? };
        let model = BertModel::load(vb, &config)?;

        let mut tokenizer =
            Tokenizer::from_file(tokenizer).map_err(|e| Error::Tokenizer(e.to_string()))?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(None)
            .map_err(|e| Error::Tokenizer(e.to_string()))?;
        let id = |t: &str| {
            tokenizer
                .token_to_id(t)
                .ok_or_else(|| Error::BadModel(format!("tokenizer has no {t} token")))
        };
        let (cls, sep, pad) = (id(es.cls)?, id(es.sep)?, id(es.pad)?);
        let prefix = |p: &str| -> Result<Vec<u32>> {
            Ok(tokenizer
                .encode(p, false)
                .map_err(|e| Error::Tokenizer(e.to_string()))?
                .get_ids()
                .to_vec())
        };
        let (query_prefix, passage_prefix) = (prefix(es.query_prefix)?, prefix(es.passage_prefix)?);
        Ok(Self {
            query_prefix,
            passage_prefix,
            model,
            tokenizer,
            device,
            cls,
            sep,
            pad,
            dims,
        })
    }

    /// Length of every vector this model returns.
    pub fn dims(&self) -> usize {
        self.dims
    }

    /// Embeds a search query (its first ~250 word pieces).
    pub fn embed_query(&self, text: &str) -> Result<Vec<f32>> {
        let enc = self.encode(text)?;
        let ids = &enc.get_ids()[..enc.len().min(WINDOW)];
        Ok(self
            .forward(&self.query_prefix, &[ids])?
            .pop()
            .unwrap_or_else(|| vec![0.0; self.dims]))
    }

    /// Embeds a document: first one chunk for the whole note (its first
    /// ~250 word pieces), then one per sentence (see `chunking`), unless the
    /// note is a single sentence. Empty text gives no chunks.
    pub fn embed_document(&self, text: &str) -> Result<Vec<Chunk>> {
        let enc = self.encode(text)?;
        let (ids, offsets) = (enc.get_ids(), enc.get_offsets());
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let chunk = |r: &std::ops::Range<usize>, vector| Chunk {
            start: offsets[r.start].0,
            end: offsets[r.end - 1].1,
            vector,
        };
        let whole = 0..ids.len().min(WINDOW);
        let mut out = Vec::new();
        if let Some(v) = self
            .forward(&self.passage_prefix, &[&ids[whole.clone()]])?
            .pop()
        {
            out.push(chunk(&whole, v));
        }
        let sentences = sentence_chunks(text, offsets, MAX_SENTENCE_CHUNKS);
        if sentences.len() > 1 || sentences.first().is_some_and(|s| *s != whole) {
            // Sentences are short, so they batch with little padding.
            let batch: Vec<&[u32]> = sentences.iter().map(|r| &ids[r.clone()]).collect();
            let vectors = self.forward(&self.passage_prefix, &batch)?;
            out.extend(sentences.iter().zip(vectors).map(|(r, v)| chunk(r, v)));
        }
        Ok(out)
    }

    fn encode(&self, text: &str) -> Result<tokenizers::Encoding> {
        self.tokenizer
            .encode(text, false)
            .map_err(|e| Error::Tokenizer(e.to_string()))
    }

    /// Runs a padded batch through BERT, each row as
    /// `[CLS] prefix row [SEP]`, and returns one unit vector per row.
    fn forward(&self, prefix: &[u32], batch: &[&[u32]]) -> Result<Vec<Vec<f32>>> {
        let extra = prefix.len() + 2;
        let len = batch.iter().map(|r| r.len()).max().unwrap_or(0) + extra;
        let mut ids = Vec::with_capacity(batch.len() * len);
        let mut mask = Vec::with_capacity(batch.len() * len);
        for row in batch {
            ids.push(self.cls);
            ids.extend_from_slice(prefix);
            ids.extend_from_slice(row);
            ids.push(self.sep);
            ids.extend(std::iter::repeat_n(self.pad, len - row.len() - extra));
            mask.extend(std::iter::repeat_n(1u32, row.len() + extra));
            mask.extend(std::iter::repeat_n(0u32, len - row.len() - extra));
        }
        let shape = (batch.len(), len);
        let ids = Tensor::from_vec(ids, shape, &self.device)?;
        let mask = Tensor::from_vec(mask, shape, &self.device)?;
        let types = ids.zeros_like()?;

        let hidden = self.model.forward(&ids, &types, Some(&mask))?; // (n, len, dims)
        let mask = mask.to_dtype(DType::F32)?.unsqueeze(2)?; // (n, len, 1)
        let summed = hidden.broadcast_mul(&mask)?.sum(1)?; // (n, dims)
        let counts = mask.sum(1)?; // (n, 1)
        let mean = summed.broadcast_div(&counts)?;
        let norm = mean.sqr()?.sum_keepdim(1)?.sqrt()?.clamp(1e-12, f64::MAX)?;
        Ok(mean.broadcast_div(&norm)?.to_vec2::<f32>()?)
    }
}
