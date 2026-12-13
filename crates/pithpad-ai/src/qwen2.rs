//! Qwen2 in GGUF form, for the writing models.
//!
//! Adapted from candle-transformers 0.11.1 (`models/quantized_qwen2.rs`,
//! MIT or Apache-2.0, Copyright the candle authors). The maths is unchanged.
//! What differs is memory:
//!
//! - The token table stays quantized. candle turns it into f32 on load:
//!   151,936 tokens x 896 dims x 4 bytes = 545 MB for Qwen2.5-0.5B, more
//!   than the rest of the model. Here only the rows for the tokens being
//!   read are decoded, so the table costs what it does on disk (94 MB).
//! - Rotary tables cover [`MAX_CONTEXT`] positions instead of the 32k the
//!   model allows; prompts here are far shorter.
//! - Attention masks are dropped with the KV cache instead of piling up,
//!   one per prompt length, for as long as the model is loaded.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use candle_core::quantized::{gguf_file, GgmlDType, QMatMul, QStorage, QTensor};
use candle_core::{bail, DType, Device, IndexOp, Module, Result, Tensor};
use candle_transformers::quantized_nn::RmsNorm;
use candle_transformers::utils::{build_causal_mask, repeat_kv};

/// Longest prompt plus answer, in tokens. Notes are cut to
/// [`crate::tasks::MAX_NOTE_TOKENS`] before they reach the model.
pub const MAX_CONTEXT: usize = 4096;

/// Token embeddings read row by row from the quantized table.
struct QEmbedding {
    table: Arc<QTensor>,
    vocab: usize,
    dim: usize,
    row_bytes: usize,
}

impl QEmbedding {
    fn new(table: Arc<QTensor>) -> Result<Self> {
        let (vocab, dim) = table.shape().dims2()?;
        let dtype = table.dtype();
        if dim % dtype.block_size() != 0 {
            bail!("token table rows ({dim}) are not whole {dtype:?} blocks");
        }
        let row_bytes = dim / dtype.block_size() * dtype.type_size();
        Ok(Self {
            table,
            vocab,
            dim,
            row_bytes,
        })
    }

    /// `(batch, seq)` token ids to `(batch, seq, dim)` f32 vectors.
    fn forward(&self, ids: &Tensor) -> Result<Tensor> {
        let (b, seq) = ids.dims2()?;
        let ids = ids.flatten_all()?.to_vec1::<u32>()?;
        let data = self.table.data()?;
        let dtype: GgmlDType = self.table.dtype();
        let mut out = Vec::with_capacity(ids.len() * self.dim);
        for id in ids {
            let id = id as usize;
            if id >= self.vocab {
                bail!("token {id} is outside the vocabulary ({})", self.vocab);
            }
            let row = &data[id * self.row_bytes..(id + 1) * self.row_bytes];
            let storage = QStorage::from_data(Cow::Borrowed(row), &Device::Cpu, dtype)?;
            let row = QTensor::new(storage, (self.dim,))?.dequantize(&Device::Cpu)?;
            out.extend(row.to_vec1::<f32>()?);
        }
        Tensor::from_vec(out, (b, seq, self.dim), &Device::Cpu)
    }
}

struct Mlp {
    w1: QMatMul,
    w2: QMatMul,
    w3: QMatMul,
}

impl Module for Mlp {
    fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        let w1 = self.w1.forward(xs)?;
        let w3 = self.w3.forward(xs)?;
        self.w2.forward(&(candle_nn::ops::silu(&w1)? * w3)?)
    }
}

struct Layer {
    wq: QMatMul,
    wk: QMatMul,
    wv: QMatMul,
    bq: Tensor,
    bk: Tensor,
    bv: Tensor,
    wo: QMatMul,
    attention_norm: RmsNorm,
    mlp: Mlp,
    ffn_norm: RmsNorm,
    n_head: usize,
    n_kv_head: usize,
    head_dim: usize,
    cos: Tensor,
    sin: Tensor,
    neg_inf: Tensor,
    kv_cache: Option<(Tensor, Tensor)>,
}

impl Layer {
    fn rotary(&self, x: &Tensor, index_pos: usize) -> Result<Tensor> {
        let (_b, _h, seq_len, _d) = x.dims4()?;
        let cos = self.cos.narrow(0, index_pos, seq_len)?;
        let sin = self.sin.narrow(0, index_pos, seq_len)?;
        candle_nn::rotary_emb::rope(&x.contiguous()?, &cos, &sin)
    }

    fn attention(&mut self, x: &Tensor, mask: Option<&Tensor>, index_pos: usize) -> Result<Tensor> {
        let (b, seq_len, n_embd) = x.dims3()?;
        let heads = |t: Tensor, n: usize| -> Result<Tensor> {
            t.reshape((b, seq_len, n, self.head_dim))?
                .transpose(1, 2)?
                .contiguous()
        };
        let q = heads(self.wq.forward(x)?.broadcast_add(&self.bq)?, self.n_head)?;
        let k = heads(self.wk.forward(x)?.broadcast_add(&self.bk)?, self.n_kv_head)?;
        let v = heads(self.wv.forward(x)?.broadcast_add(&self.bv)?, self.n_kv_head)?;
        let q = self.rotary(&q, index_pos)?;
        let k = self.rotary(&k, index_pos)?;

        let (k, v) = match &self.kv_cache {
            Some((kc, vc)) if index_pos > 0 => {
                (Tensor::cat(&[kc, &k], 2)?, Tensor::cat(&[vc, &v], 2)?)
            }
            _ => (k, v),
        };
        self.kv_cache = Some((k.clone(), v.clone()));

        let k = repeat_kv(k, self.n_head / self.n_kv_head)?;
        let v = repeat_kv(v, self.n_head / self.n_kv_head)?;
        let att = (q.matmul(&k.t()?)? / (self.head_dim as f64).sqrt())?;
        let att = match mask {
            None => att,
            Some(mask) => {
                let mask = mask.broadcast_as(att.shape())?;
                mask.where_cond(&self.neg_inf.broadcast_as(att.shape().dims())?, &att)?
            }
        };
        let att = candle_nn::ops::softmax_last_dim(&att)?;
        let y = att.matmul(&v.contiguous()?)?;
        let y = y.transpose(1, 2)?.reshape(&[b, seq_len, n_embd])?;
        self.wo.forward(&y)
    }
}

pub struct ModelWeights {
    embed: QEmbedding,
    layers: Vec<Layer>,
    norm: RmsNorm,
    output: QMatMul,
    masks: HashMap<(usize, usize), Tensor>,
    context: usize,
}

fn rotary_tables(
    head_dim: usize,
    base: f32,
    positions: usize,
    device: &Device,
) -> Result<(Tensor, Tensor)> {
    let theta: Vec<f32> = (0..head_dim)
        .step_by(2)
        .map(|i| 1f32 / base.powf(i as f32 / head_dim as f32))
        .collect();
    let theta = Tensor::new(theta.as_slice(), device)?;
    let angles = Tensor::arange(0, positions as u32, device)?
        .to_dtype(DType::F32)?
        .reshape((positions, 1))?
        .matmul(&theta.reshape((1, theta.elem_count()))?)?;
    Ok((angles.cos()?, angles.sin()?))
}

impl ModelWeights {
    pub fn from_gguf<R: std::io::Seek + std::io::Read>(
        ct: gguf_file::Content,
        reader: &mut R,
        device: &Device,
    ) -> Result<Self> {
        let md = |s: &str| match ct.metadata.get(s) {
            None => bail!("cannot find {s} in metadata"),
            Some(v) => Ok(v),
        };
        let head_count = md("qwen2.attention.head_count")?.to_u32()? as usize;
        let head_count_kv = md("qwen2.attention.head_count_kv")?.to_u32()? as usize;
        let embedding_length = md("qwen2.embedding_length")?.to_u32()? as usize;
        let context = (md("qwen2.context_length")?.to_u32()? as usize).min(MAX_CONTEXT);
        let block_count = md("qwen2.block_count")?.to_u32()? as usize;
        let eps = md("qwen2.attention.layer_norm_rms_epsilon")?.to_f32()? as f64;
        let rope_base = md("qwen2.rope.freq_base")
            .and_then(|m| m.to_f32())
            .unwrap_or(10000f32);
        let head_dim = embedding_length / head_count;
        let neg_inf = Tensor::new(f32::NEG_INFINITY, device)?;

        let mut tensor = |name: &str| ct.tensor(reader, name, device);
        let table = Arc::new(tensor("token_embd.weight")?);
        let norm = RmsNorm::from_qtensor(tensor("output_norm.weight")?, eps)?;
        // Models with tied embeddings have no output matrix: share the table.
        let output = match tensor("output.weight") {
            Ok(w) => QMatMul::from_qtensor(w)?,
            Err(_) => QMatMul::from_arc(table.clone())?,
        };
        let (cos, sin) = rotary_tables(head_dim, rope_base, context, device)?;

        let mut layers = Vec::with_capacity(block_count);
        for i in 0..block_count {
            let mut w = |part: &str| tensor(&format!("blk.{i}.{part}"));
            layers.push(Layer {
                wq: QMatMul::from_qtensor(w("attn_q.weight")?)?,
                wk: QMatMul::from_qtensor(w("attn_k.weight")?)?,
                wv: QMatMul::from_qtensor(w("attn_v.weight")?)?,
                bq: w("attn_q.bias")?.dequantize(device)?,
                bk: w("attn_k.bias")?.dequantize(device)?,
                bv: w("attn_v.bias")?.dequantize(device)?,
                wo: QMatMul::from_qtensor(w("attn_output.weight")?)?,
                attention_norm: RmsNorm::from_qtensor(w("attn_norm.weight")?, eps)?,
                mlp: Mlp {
                    w1: QMatMul::from_qtensor(w("ffn_gate.weight")?)?,
                    w2: QMatMul::from_qtensor(w("ffn_down.weight")?)?,
                    w3: QMatMul::from_qtensor(w("ffn_up.weight")?)?,
                },
                ffn_norm: RmsNorm::from_qtensor(w("ffn_norm.weight")?, eps)?,
                n_head: head_count,
                n_kv_head: head_count_kv,
                head_dim,
                cos: cos.clone(),
                sin: sin.clone(),
                neg_inf: neg_inf.clone(),
                kv_cache: None,
            });
        }
        Ok(Self {
            embed: QEmbedding::new(table)?,
            layers,
            norm,
            output,
            masks: HashMap::new(),
            context,
        })
    }

    /// Tokens of prompt plus answer the model can take.
    pub fn context(&self) -> usize {
        self.context
    }

    fn mask(&mut self, seq_len: usize, index_pos: usize, device: &Device) -> Result<Tensor> {
        let key = (seq_len, index_pos + seq_len);
        if let Some(mask) = self.masks.get(&key) {
            return Ok(mask.clone());
        }
        let mask = build_causal_mask(seq_len, index_pos, device)?;
        self.masks.insert(key, mask.clone());
        Ok(mask)
    }

    /// Forgets the previous conversation: the KV cache and the masks.
    pub fn clear_kv_cache(&mut self) {
        for layer in &mut self.layers {
            layer.kv_cache = None;
        }
        self.masks.clear();
    }

    /// Logits for the token after `x` (`(batch, seq)` ids starting at
    /// position `index_pos`).
    pub fn forward(&mut self, x: &Tensor, index_pos: usize) -> Result<Tensor> {
        let (_b, seq_len) = x.dims2()?;
        if index_pos + seq_len > self.context {
            bail!(
                "the text is too long for the model ({} tokens, at most {})",
                index_pos + seq_len,
                self.context
            );
        }
        let mask = if seq_len == 1 {
            None
        } else {
            Some(self.mask(seq_len, index_pos, x.device())?)
        };
        let mut h = self.embed.forward(x)?;
        for layer in &mut self.layers {
            let attn =
                layer.attention(&layer.attention_norm.forward(&h)?, mask.as_ref(), index_pos)?;
            let x = (attn + &h)?;
            let mlp = layer.mlp.forward(&layer.ffn_norm.forward(&x)?)?;
            h = (mlp + x)?;
        }
        let h = self.norm.forward(&h)?;
        self.output.forward(&h.i((.., seq_len - 1, ..))?)
    }
}
