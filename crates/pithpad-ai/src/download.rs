//! Fetches model files from Hugging Face once, into the app's own folder.
//! After that, everything loads from disk and works offline.
//!
//! Files land where the `huggingface_hub` cache would put them for a pinned
//! commit, `models--{org}--{name}/snapshots/{commit}/{file}`, so files the
//! app downloaded with earlier versions are still found. A download goes to
//! a `.part` file first, can be cancelled, and resumes where it stopped.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Error, Result};

/// One file of a model, from a repo pinned to a commit so every install
/// gets exactly the same bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelFile {
    pub repo: &'static str,
    pub revision: &'static str,
    pub name: &'static str,
}

impl ModelFile {
    /// Where this file lives under `models_dir`.
    pub fn path(&self, models_dir: &Path) -> PathBuf {
        models_dir
            .join(format!("models--{}", self.repo.replace('/', "--")))
            .join("snapshots")
            .join(self.revision)
            .join(self.name)
    }

    fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.name
        )
    }
}

/// How a model's files are run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModelKind {
    /// A BERT sentence embedder. Files: config.json, tokenizer.json,
    /// model.safetensors.
    Embedding(EmbedSpec),
    /// A Qwen2 chat model in GGUF form. Files: the .gguf, tokenizer.json.
    QwenGguf,
    /// A Qwen3 chat model in GGUF form, run without its thinking step.
    /// Files: the .gguf, tokenizer.json.
    Qwen3Gguf,
    /// A Liquid AI LFM2 chat model in GGUF form. Files: the .gguf,
    /// tokenizer.json.
    Lfm2Gguf,
    /// Pleias-RAG: a Llama model trained to answer from given sources, with
    /// its own prompt format. Files: config.json, tokenizer.json,
    /// model.safetensors.
    PleiasRag,
    /// A TinyASR speech recognizer for one language. Files: the gzipped
    /// recognizer (.tzf.gz), the gzipped voice detector (.onnx.gz).
    Speech {
        /// The language to listen for, as the model names it.
        lang: &'static str,
    },
}

/// What differs between embedding models.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmbedSpec {
    /// Text put before a query / a note, for models trained with them.
    pub query_prefix: &'static str,
    pub passage_prefix: &'static str,
    /// Start, end and padding tokens.
    pub cls: &'static str,
    pub sep: &'static str,
    pub pad: &'static str,
    /// Meaning matches below this cosine similarity are noise. Measured per
    /// model with examples/similarity.rs: each spreads its scores
    /// differently.
    pub min_similarity: f32,
    /// The cut-off for "close in meaning" (note to note, compared through
    /// each note's average vector).
    pub related_similarity: f32,
    /// An answer sentence cites a source sentence when their similarity is
    /// at least `cite_floor`, and either at least `cite_similarity` or
    /// backed by two shared content words. Similarity alone can't tell a
    /// paraphrase from a different fact on the same topic (measured with
    /// examples/similarity.rs).
    pub cite_similarity: f32,
    pub cite_floor: f32,
}

/// A model the app can download and run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelSpec {
    /// Stable id; for embeddings it is stored with each vector, so a model
    /// change re-indexes.
    pub id: &'static str,
    /// Short name for people.
    pub name: &'static str,
    /// One line on what it is good for.
    pub about: &'static str,
    pub files: &'static [ModelFile],
    /// Total download size in bytes.
    pub approx_bytes: u64,
    pub kind: ModelKind,
}

const MINILM_REPO: &str = "sentence-transformers/all-MiniLM-L6-v2";
const MINILM_REV: &str = "1110a243fdf4706b3f48f1d95db1a4f5529b4d41";

/// sentence-transformers/all-MiniLM-L6-v2: 384-dimension English sentence
/// embeddings, about 90 MB, fast on any CPU.
pub const MINILM: ModelSpec = ModelSpec {
    // Bump the suffix when chunking changes, so old vectors are rebuilt.
    id: "all-MiniLM-L6-v2@1110a24/s1",
    name: "all-MiniLM-L6-v2",
    about: "English. Small and quick.",
    files: &[
        ModelFile {
            repo: MINILM_REPO,
            revision: MINILM_REV,
            name: "config.json",
        },
        ModelFile {
            repo: MINILM_REPO,
            revision: MINILM_REV,
            name: "tokenizer.json",
        },
        ModelFile {
            repo: MINILM_REPO,
            revision: MINILM_REV,
            name: "model.safetensors",
        },
    ],
    approx_bytes: 91_000_000,
    kind: ModelKind::Embedding(EmbedSpec {
        query_prefix: "",
        passage_prefix: "",
        cls: "[CLS]",
        sep: "[SEP]",
        pad: "[PAD]",
        // Related 0.30-0.47, unrelated -0.06-0.00.
        min_similarity: 0.25,
        // Related notes 0.23-0.57, unrelated -0.06-0.13.
        related_similarity: 0.25,
        // Same fact 0.57-0.94; different facts on the same topic up to 0.50.
        cite_similarity: 0.6,
        cite_floor: 0.45,
    }),
};

const E5_REPO: &str = "intfloat/multilingual-e5-small";
const E5_REV: &str = "614241f622f53c4eeff9890bdc4f31cfecc418b3";

/// intfloat/multilingual-e5-small: 384 dimensions, about 100 languages.
pub const E5_SMALL: ModelSpec = ModelSpec {
    id: "multilingual-e5-small@614241f/s1",
    name: "multilingual-e5-small",
    about: "About 100 languages. Slower to index.",
    files: &[
        ModelFile {
            repo: E5_REPO,
            revision: E5_REV,
            name: "config.json",
        },
        ModelFile {
            repo: E5_REPO,
            revision: E5_REV,
            name: "tokenizer.json",
        },
        ModelFile {
            repo: E5_REPO,
            revision: E5_REV,
            name: "model.safetensors",
        },
    ],
    approx_bytes: 487_724_985,
    kind: ModelKind::Embedding(EmbedSpec {
        query_prefix: "query: ",
        passage_prefix: "passage: ",
        cls: "<s>",
        sep: "</s>",
        pad: "<pad>",
        // e5 scores everything high: related 0.81-0.87, unrelated 0.71-0.78.
        min_similarity: 0.80,
        // Note to note it barely separates: related 0.80-0.87, unrelated
        // 0.74-0.83 (whole notes); average vectors score ~0.03 higher. So
        // only clearly related notes are shown.
        related_similarity: 0.88,
        // Same fact 0.85-0.97; different facts on the same topic up to 0.90.
        cite_similarity: 0.93,
        cite_floor: 0.83,
    }),
};

/// Qwen2.5-0.5B-Instruct, 4-bit (Q4_K_M) GGUF: a small instruction-following
/// model for summaries, titles and tags. The weights and the tokenizer come
/// from Qwen's two official repos.
pub const QWEN25_05B: ModelSpec = ModelSpec {
    id: "qwen2.5-0.5b-instruct-q4_k_m@9217f5d",
    name: "Qwen2.5-0.5B",
    about: "The default. Quick, and good enough for most notes.",
    files: &[
        ModelFile {
            repo: "Qwen/Qwen2.5-0.5B-Instruct-GGUF",
            revision: "9217f5db79a29953eb74d5343926648285ec7e67",
            name: "qwen2.5-0.5b-instruct-q4_k_m.gguf",
        },
        ModelFile {
            repo: "Qwen/Qwen2.5-0.5B-Instruct",
            revision: "7ae557604adf67be50417f59c2c2f167def9a775",
            name: "tokenizer.json",
        },
    ],
    approx_bytes: 498_431_677,
    kind: ModelKind::QwenGguf,
};

/// Qwen2.5-1.5B-Instruct, 4-bit: fuller summaries and better titles,
/// about two thirds the speed of the 0.5B.
pub const QWEN25_15B: ModelSpec = ModelSpec {
    id: "qwen2.5-1.5b-instruct-q4_k_m@91cad51",
    name: "Qwen2.5-1.5B",
    about: "Fuller summaries and better titles, at about two thirds of the speed.",
    files: &[
        ModelFile {
            repo: "Qwen/Qwen2.5-1.5B-Instruct-GGUF",
            revision: "91cad51170dc346986eccefdc2dd33a9da36ead9",
            name: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        },
        ModelFile {
            repo: "Qwen/Qwen2.5-1.5B-Instruct",
            revision: "989aa7980e4cf806f80c7fef2b1adb7bc71aa306",
            name: "tokenizer.json",
        },
    ],
    approx_bytes: 1_124_352_381,
    kind: ModelKind::QwenGguf,
};

/// Qwen3-0.6B-Instruct, 8-bit (Qwen publishes no 4-bit file). Being
/// compared with Qwen2.5 (examples/ask_eval.rs); not offered in the app.
pub const QWEN3_06B: ModelSpec = ModelSpec {
    id: "qwen3-0.6b-q8_0@23749fe",
    name: "Qwen3-0.6B",
    about: "Newer Qwen, about the size of the default.",
    files: &[
        ModelFile {
            repo: "Qwen/Qwen3-0.6B-GGUF",
            revision: "23749fefcc72300e3a2ad315e1317431b06b590a",
            name: "Qwen3-0.6B-Q8_0.gguf",
        },
        ModelFile {
            repo: "Qwen/Qwen3-0.6B",
            revision: "c1899de289a04d12100db370d81485cdf75e47ca",
            name: "tokenizer.json",
        },
    ],
    approx_bytes: 650_869_342,
    kind: ModelKind::Qwen3Gguf,
};

/// LFM2-350M, 4-bit. Liquid AI's licence limits commercial use above a
/// revenue threshold. Being compared; not offered in the app.
pub const LFM2_350M: ModelSpec = ModelSpec {
    id: "lfm2-350m-q4_k_m@8fdc9d5",
    name: "LFM2-350M",
    about: "Liquid AI's small model, quick on a CPU.",
    files: &[
        ModelFile {
            repo: "LiquidAI/LFM2-350M-GGUF",
            revision: "8fdc9d526b7ed346b19257551b05816c7912ecc2",
            name: "LFM2-350M-Q4_K_M.gguf",
        },
        ModelFile {
            repo: "LiquidAI/LFM2-350M",
            revision: "f37d3f5c8c5484bc01dad379a595cf4c68c4e70e",
            name: "tokenizer.json",
        },
    ],
    approx_bytes: 234_041_802,
    kind: ModelKind::Lfm2Gguf,
};

/// Pleias-RAG-350M: trained to answer from sources and cite them. Full
/// precision (no quantized file is published). Being compared; not
/// offered in the app.
pub const PLEIAS_RAG_350M: ModelSpec = ModelSpec {
    id: "pleias-rag-350m@db001b2",
    name: "Pleias-RAG-350M",
    about: "Made for answering from documents.",
    files: &[
        ModelFile {
            repo: "PleIAs/Pleias-RAG-350M",
            revision: "db001b29a33532583d14979c3c38ef04b6d59352",
            name: "config.json",
        },
        ModelFile {
            repo: "PleIAs/Pleias-RAG-350M",
            revision: "db001b29a33532583d14979c3c38ef04b6d59352",
            name: "tokenizer.json",
        },
        ModelFile {
            repo: "PleIAs/Pleias-RAG-350M",
            revision: "db001b29a33532583d14979c3c38ef04b6d59352",
            name: "model.safetensors",
        },
    ],
    approx_bytes: 709_653_555,
    kind: ModelKind::PleiasRag,
};

const TINYASR_REPO: &str = "TelegramMessenger/TinyASR";
const TINYASR_REV: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";

/// TinyASR's English recognizer, for voice typing. 7.8% word errors on 147
/// FLEURS test clips (examples/dictate.rs). The file also knows Russian and
/// Ukrainian; only English is offered.
pub const SPEECH_EN: ModelSpec = ModelSpec {
    id: "tinyasr-en@0b8ad96",
    name: "TinyASR English",
    about: "English, with punctuation. About 100 MB of memory while in use.",
    files: &[
        ModelFile {
            repo: TINYASR_REPO,
            revision: TINYASR_REV,
            name: "models/en-ru-uk.tzf.gz",
        },
        ModelFile {
            repo: TINYASR_REPO,
            revision: TINYASR_REV,
            name: "models/silero_vad.onnx.gz",
        },
    ],
    approx_bytes: 35_337_796,
    kind: ModelKind::Speech { lang: "en" },
};

/// Writing models offered in settings, smallest first.
///
/// SmolLM2-135M was tried and dropped: its titles were sentence fragments
/// and its answers invented facts (see examples/ask.rs and prompts.rs).
pub const WRITING_MODELS: &[ModelSpec] = &[QWEN25_05B, QWEN25_15B];
/// Search (embedding) models offered in settings.
pub const SEARCH_MODELS: &[ModelSpec] = &[MINILM, E5_SMALL];
/// Speech models for voice typing. Optional: nothing downloads one unasked.
pub const SPEECH_MODELS: &[ModelSpec] = &[SPEECH_EN];

/// Every model the app offers.
pub fn all_models() -> impl Iterator<Item = &'static ModelSpec> {
    WRITING_MODELS
        .iter()
        .chain(SEARCH_MODELS)
        .chain(SPEECH_MODELS)
}

/// Finds an offered model by id.
pub fn model_by_id(id: &str) -> Option<ModelSpec> {
    all_models().find(|m| m.id == id).copied()
}

impl ModelSpec {
    /// Local paths of all files, if every one is already downloaded.
    pub fn local_files(&self, models_dir: &Path) -> Option<Vec<PathBuf>> {
        self.files
            .iter()
            .map(|f| Some(f.path(models_dir)).filter(|p| p.is_file()))
            .collect()
    }

    /// The embedding settings, for embedding models.
    pub fn embed_spec(&self) -> Option<EmbedSpec> {
        match self.kind {
            ModelKind::Embedding(e) => Some(e),
            _ => None,
        }
    }

    /// Whether this model writes text (summaries, answers).
    pub fn is_writer(&self) -> bool {
        !matches!(
            self.kind,
            ModelKind::Embedding(_) | ModelKind::Speech { .. }
        )
    }

    /// Bytes this model's files take on disk, finished or partial.
    pub fn size_on_disk(&self, models_dir: &Path) -> u64 {
        self.files
            .iter()
            .map(|f| {
                let p = f.path(models_dir);
                let len = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
                len(&p) + len(&part_path(&p))
            })
            .sum()
    }

    /// Deletes this model's files (and partial downloads).
    pub fn delete(&self, models_dir: &Path) -> Result<()> {
        for f in self.files {
            let p = f.path(models_dir);
            // Older downloads are links into the hub cache's blobs folder:
            // remove what the link points at too, or the space stays used.
            if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
                if let Ok(target) = std::fs::canonicalize(&p) {
                    std::fs::remove_file(target)?;
                }
            }
            for p in [part_path(&p), p] {
                match std::fs::remove_file(&p) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Downloads whatever is missing and returns the local paths, in the
    /// order of [`ModelSpec::files`]. `on_progress(done, total)` is called
    /// as bytes arrive; returning `false` from it cancels the download (the
    /// error is then [`Error::Cancelled`] and the partial file is kept, so
    /// the next attempt resumes).
    pub fn download(
        &self,
        models_dir: &Path,
        mut on_progress: impl FnMut(u64, u64) -> bool,
    ) -> Result<Vec<PathBuf>> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(60))
            .user_agent(concat!("pithpad/", env!("CARGO_PKG_VERSION")))
            .build();
        let total = self.approx_bytes;
        let mut done_before = 0u64;
        let mut paths = Vec::with_capacity(self.files.len());
        for file in self.files {
            let path = file.path(models_dir);
            if !path.is_file() {
                fetch(&agent, file, &path, |got| {
                    on_progress((done_before + got).min(total), total)
                })?;
            }
            done_before += std::fs::metadata(&path).map_or(0, |m| m.len());
            if !on_progress(done_before.min(total), total) {
                return Err(Error::Cancelled);
            }
            paths.push(path);
        }
        Ok(paths)
    }
}

fn part_path(p: &Path) -> PathBuf {
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    p.with_file_name(name)
}

/// Downloads one file to `dest` through `dest.part`, resuming a partial
/// file. `on_bytes(bytes_so_far)` returns `false` to cancel.
fn fetch(
    agent: &ureq::Agent,
    file: &ModelFile,
    dest: &Path,
    mut on_bytes: impl FnMut(u64) -> bool,
) -> Result<()> {
    let err = |message: String| Error::Download {
        file: file.name.into(),
        message,
    };
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = part_path(dest);
    let mut have = std::fs::metadata(&part).map_or(0, |m| m.len());
    let mut req = agent.get(&file.url());
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        // The partial file is already complete (or bigger than the file).
        Err(ureq::Error::Status(416, _)) if have > 0 => {
            std::fs::rename(&part, dest)?;
            return Ok(());
        }
        Err(e) => return Err(err(e.to_string())),
    };
    let resumed = resp.status() == 206;
    if !resumed {
        have = 0; // the server sent the whole file
    }
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)?;
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    if !on_bytes(have) {
        return Err(Error::Cancelled);
    }
    loop {
        let n = reader.read(&mut buf).map_err(|e| err(e.to_string()))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        have += n as u64;
        if !on_bytes(have) {
            out.flush()?;
            return Err(Error::Cancelled);
        }
    }
    out.flush()?;
    drop(out);
    std::fs::rename(&part, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_match_the_hub_cache_layout() {
        let f = ModelFile {
            repo: "org/name",
            revision: "abc",
            name: "model.gguf",
        };
        assert_eq!(
            f.path(Path::new("/m")),
            PathBuf::from("/m/models--org--name/snapshots/abc/model.gguf")
        );
        assert_eq!(
            part_path(&f.path(Path::new("/m"))).file_name().unwrap(),
            "model.gguf.part"
        );
    }

    #[test]
    fn ids_are_unique_and_findable() {
        let all: Vec<_> = all_models().collect();
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| b.id != a.id));
            assert_eq!(model_by_id(a.id), Some(**a));
        }
    }

    #[test]
    fn missing_files_and_delete() {
        let dir = std::env::temp_dir().join(format!("pithpad-dl-{}", std::process::id()));
        assert!(MINILM.local_files(&dir).is_none());
        let p = MINILM.files[0].path(&dir);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{}").unwrap();
        std::fs::write(part_path(&MINILM.files[2].path(&dir)), b"12345").unwrap();
        assert_eq!(MINILM.size_on_disk(&dir), 7);
        MINILM.delete(&dir).unwrap();
        assert_eq!(MINILM.size_on_disk(&dir), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
