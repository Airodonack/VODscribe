//! The speech model as a test has it (`SpeechModel`): three small files in
//! place of the real one's 950 MB (model.rs `CPU_MODEL`), pinned by their
//! size and SHA-256 as the real ones are, and served from a host of the
//! test's own. It has the real one's id, so it's installed in the same
//! folder. It's the model of one library, the one whose models' folder the
//! test names (`model::speech_model`'s seam, `given`); every other library
//! has the real one.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

use sha2::{Digest, Sha256};

use super::Net;
use crate::model::{CPU_MODEL, ModelFile, ModelSpec};

/// Bytes of each file: enough that a download held partway is partway.
const FILE: usize = 48 * 1024;

/// Its files, in the order they're downloaded.
static FILES: LazyLock<[(&'static str, Vec<u8>); 3]> = LazyLock::new(|| {
    let bytes = |seed: u8| -> Vec<u8> { (0..FILE).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect() };
    [("decoder.int8.onnx", bytes(1)), ("encoder.int8.onnx", bytes(2)), ("tokens.txt", bytes(3))]
});

static SPEC: LazyLock<ModelSpec> = LazyLock::new(|| {
    let pinned = |(name, bytes): &(&'static str, Vec<u8>)| ModelFile {
        name,
        size: bytes.len() as u64,
        sha256: Box::leak(crate::net::hex(&Sha256::digest(bytes)).into_boxed_str()),
    };
    let files: Vec<ModelFile> = FILES.iter().map(pinned).collect();
    ModelSpec { id: CPU_MODEL.id, name: CPU_MODEL.name, files: Box::leak(files.into_boxed_slice()) }
});

/// The libraries given one, by their models' folder, each with the address
/// its files are served from.
static GIVEN: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

fn libraries() -> MutexGuard<'static, Vec<(PathBuf, String)>> {
    GIVEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The small speech model of one library, while it's held.
pub struct SpeechModel {
    base: String,
}

impl SpeechModel {
    /// The one of the library whose models are in `models_root`
    /// (`Paths::models`), not downloaded yet, its files on a host named for
    /// this call, so tests at once don't share one.
    pub fn at(models_root: &Path) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = format!("https://speech-{}-{n}.test", std::process::id());
        libraries().push((models_root.to_path_buf(), base.clone()));
        SpeechModel { base }
    }

    /// Whether a test gives the library whose models are in `models_root` its own.
    pub fn is_given(models_root: &Path) -> bool {
        given(models_root).is_some()
    }

    /// The address its files are served from.
    pub fn host(&self) -> &str {
        &self.base
    }

    /// Each file it downloads, in the order it downloads them: its link and its bytes.
    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        FILES.iter().map(|(name, bytes)| (format!("{}/{}/{name}", self.base, SPEC.id), bytes.clone())).collect()
    }

    /// Its size, in bytes.
    pub fn total_bytes(&self) -> u64 {
        SPEC.total_bytes()
    }

    /// The host of the one given the library whose models are in
    /// `models_root`, if one is, is `net`'s: what nothing answers there gets
    /// 404, never the real network.
    pub fn hosted_by(net: &Net, models_root: &Path) {
        if let Some((_, base)) = libraries().iter().find(|(root, _)| root == models_root) {
            net.public(base.trim_start_matches("https://"));
        }
    }

    /// `net` serves its files, each as a server that honours ranges.
    pub fn served_by(&self, net: &Net) {
        for (url, bytes) in self.files() {
            net.serves(&url, bytes);
        }
    }
}

impl Drop for SpeechModel {
    fn drop(&mut self) {
        libraries().retain(|(_, base)| *base != self.base);
    }
}

/// The model a test gives the library whose models are in `models_root`,
/// if one does (`model::speech_model`).
pub(crate) fn given(models_root: &Path) -> Option<&'static ModelSpec> {
    libraries().iter().any(|(root, _)| root == models_root).then(|| LazyLock::force(&SPEC))
}

/// Where the files of `spec` are served from for the library whose models
/// are in `models_root`, if it's the one a test gives it (`model::install`).
pub(crate) fn base_of(models_root: &Path, spec: &ModelSpec) -> Option<String> {
    let ours = std::ptr::eq(spec, LazyLock::force(&SPEC));
    libraries().iter().find(|(root, _)| ours && root == models_root).map(|(_, base)| base.clone())
}
