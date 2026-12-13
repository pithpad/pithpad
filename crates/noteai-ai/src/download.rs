//! Fetches model files from Hugging Face once, into the app's own folder.
//! After that, everything loads from disk and works offline.

use std::path::{Path, PathBuf};

use hf_hub::api::sync::ApiBuilder;
use hf_hub::api::Progress;
use hf_hub::{Cache, Repo, RepoType};

use crate::error::{Error, Result};

/// One file of a model, from a repo pinned to a commit so every install
/// gets exactly the same bytes.
#[derive(Debug, Clone, Copy)]
pub struct ModelFile {
    pub repo: &'static str,
    pub revision: &'static str,
    pub name: &'static str,
}

impl ModelFile {
    fn repo(&self) -> Repo {
        Repo::with_revision(self.repo.into(), RepoType::Model, self.revision.into())
    }
}

/// A model the app can download and run.
#[derive(Debug, Clone, Copy)]
pub struct ModelSpec {
    /// Stable id; for embeddings it is stored with each vector, so a model
    /// change re-indexes.
    pub id: &'static str,
    /// Short name for people.
    pub name: &'static str,
    pub files: &'static [ModelFile],
    /// Total download size, for the progress bar.
    pub approx_bytes: u64,
}

const MINILM_REPO: &str = "sentence-transformers/all-MiniLM-L6-v2";
const MINILM_REV: &str = "1110a243fdf4706b3f48f1d95db1a4f5529b4d41";

/// sentence-transformers/all-MiniLM-L6-v2: 384-dimension English sentence
/// embeddings, about 90 MB, fast on any CPU.
pub const MINILM: ModelSpec = ModelSpec {
    // Bump the suffix when chunking changes, so old vectors are rebuilt.
    id: "all-MiniLM-L6-v2@1110a24/s1",
    name: "MiniLM",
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
};

/// Qwen2.5-0.5B-Instruct, 4-bit (Q4_K_M) GGUF: a small instruction-following
/// model for summaries, titles and tags. The weights and the tokenizer come
/// from Qwen's two official repos.
pub const QWEN25_05B: ModelSpec = ModelSpec {
    id: "qwen2.5-0.5b-instruct-q4_k_m@9217f5d",
    name: "Qwen2.5-0.5B",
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
};

impl ModelSpec {
    /// Local paths of all files, if every one is already downloaded.
    pub fn local_files(&self, models_dir: &Path) -> Option<Vec<PathBuf>> {
        let cache = Cache::new(models_dir.to_path_buf());
        self.files
            .iter()
            .map(|f| cache.repo(f.repo()).get(f.name))
            .collect()
    }

    /// Downloads whatever is missing and returns the local paths, in the
    /// order of [`ModelSpec::files`]. `on_progress(done, total)` is called
    /// as bytes arrive.
    pub fn download(
        &self,
        models_dir: &Path,
        mut on_progress: impl FnMut(u64, u64),
    ) -> Result<Vec<PathBuf>> {
        std::fs::create_dir_all(models_dir)?;
        let api = ApiBuilder::new()
            .with_cache_dir(models_dir.to_path_buf())
            .with_progress(false)
            .build()
            .map_err(|e| Error::Download {
                file: self.name.into(),
                message: e.to_string(),
            })?;
        let cache = Cache::new(models_dir.to_path_buf());

        let mut done = 0u64;
        let mut paths = Vec::with_capacity(self.files.len());
        for file in self.files {
            if let Some(path) = cache.repo(file.repo()).get(file.name) {
                done += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                on_progress(done.min(self.approx_bytes), self.approx_bytes);
                paths.push(path);
                continue;
            }
            let progress = Reporter {
                base: done,
                seen: 0,
                total: self.approx_bytes,
                on_progress: &mut on_progress,
            };
            let path = api
                .repo(file.repo())
                .download_with_progress(file.name, progress)
                .map_err(|e| Error::Download {
                    file: file.name.into(),
                    message: e.to_string(),
                })?;
            done += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            paths.push(path);
        }
        on_progress(self.approx_bytes, self.approx_bytes);
        Ok(paths)
    }
}

struct Reporter<'a, F: FnMut(u64, u64)> {
    base: u64,
    seen: u64,
    total: u64,
    on_progress: &'a mut F,
}

impl<F: FnMut(u64, u64)> Progress for Reporter<'_, F> {
    fn init(&mut self, _size: usize, _filename: &str) {}

    fn update(&mut self, size: usize) {
        self.seen += size as u64;
        (self.on_progress)((self.base + self.seen).min(self.total), self.total);
    }

    fn finish(&mut self) {}
}
