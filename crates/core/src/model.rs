//! Speech models: Parakeet TDT 0.6B v3, exported and quantized by
//! tools/model-export and served from VODscribe's model bucket. Every file is
//! pinned by size and SHA-256.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result};

use crate::{Progress, fresh, net};

/// Where model files are served from, as `<base>/<model id>/<file>`: the
/// `vodscribe` R2 bucket, on its custom domain.
const MODELS_BASE_URL: &str = "https://dl.vodscribe.com/models";

/// `VODSCRIBE_MODELS_URL` overrides the server in debug builds, e.g. to test
/// against a local one.
fn base_url() -> String {
    let dev = cfg!(debug_assertions).then(|| std::env::var("VODSCRIBE_MODELS_URL").ok()).flatten();
    dev.unwrap_or_else(|| MODELS_BASE_URL.to_string())
}

pub struct ModelFile {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub struct ModelSpec {
    pub id: &'static str,
    /// The exact model, for progress.
    pub name: &'static str,
    pub files: &'static [ModelFile],
}

impl ModelSpec {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// For the CPU: weight-only int8 with int8 math, within ~1% of fp32.
pub const CPU_MODEL: ModelSpec = ModelSpec {
    id: "parakeet-tdt-0.6b-v3-int8wo",
    name: "Parakeet TDT 0.6B v3 (int8)",
    files: &[
        ModelFile {
            name: "decoder.int8.onnx",
            size: 47233763,
            sha256: "1d9e0a3abd09af7e4ab9584d2b93b0e0430c0dadc0343502ac2e39b3d77ede3a",
        },
        ModelFile {
            name: "encoder.int8.onnx",
            size: 41894229,
            sha256: "c5a5164abc5ff7acb6fce27d307cee6592edd0f3ba3b93c1bf6be531f3d2d348",
        },
        ModelFile {
            name: "encoder.int8.weights",
            size: 854036480,
            sha256: "1ba8d31d5afa25fb26e84945f6758101d3b7b9f1cc20b3ee1878e674e031020f",
        },
        ModelFile {
            name: "joiner.int8.onnx",
            size: 6549064,
            sha256: "48e276e539ef1e08e9c56a0ca13494a6b77206102b2a326cd145c2960daac4b1",
        },
        ModelFile {
            name: "tokens.txt",
            size: 93939,
            sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
        },
    ],
};

/// For NVIDIA GPUs: mixed-precision fp16, half the VRAM of fp32 at the same speed.
pub const GPU_MODEL: ModelSpec = ModelSpec {
    id: "parakeet-tdt-0.6b-v3-fp16",
    name: "Parakeet TDT 0.6B v3 (fp16)",
    files: &[
        ModelFile {
            name: "decoder.fp16.onnx",
            size: 23621639,
            sha256: "379bc61b3adb0e7bd1f0e73d5e663d554ec382a4e863ced2c2cc2dac71541cbd",
        },
        ModelFile {
            name: "encoder.fp16.onnx",
            size: 21835082,
            sha256: "7d92e4ed3b41543db59e795c32b24bce8dfc2d19ae19f332924624e98841b6d7",
        },
        ModelFile {
            name: "encoder.fp16.weights",
            size: 1218199040,
            sha256: "4c926a41b3e318fc0c554d69e31d6bb77593c189980981ab15da342c86cb75cc",
        },
        ModelFile {
            name: "joiner.fp16.onnx",
            size: 12645840,
            sha256: "0785eecb0e428ae84b660da6c161696d0e5881008067f99edca0a9c7f5f7ed3a",
        },
        ModelFile {
            name: "tokens.txt",
            size: 93939,
            sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
        },
    ],
};

/// The model a transcript imported with annotations is recorded as made by
/// (`annotations.rs`): not one of ours, and not one to transcribe again with.
pub const IMPORTED_MODEL: &str = "imported";

/// Whether transcripts from model `id` are as good as this version produces.
/// An imported one counts: a newer model of ours isn't a reason to replace it.
pub fn is_current(id: &str) -> bool {
    id == CPU_MODEL.id || id == GPU_MODEL.id || id == IMPORTED_MODEL
}

pub fn model_dir(models_root: &Path, spec: &ModelSpec) -> PathBuf {
    models_root.join(spec.id)
}

/// The speech model the library whose models are in `models_root`
/// transcribes with: `CPU_MODEL`. In a test build, the test's own where it
/// gives one for that folder (`testkit::speech`), of the same id.
pub fn speech_model(models_root: &Path) -> &'static ModelSpec {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(spec) = crate::testkit::speech::given(models_root) {
        return spec;
    }
    // The real one is the same for every folder.
    let _ = models_root;
    &CPU_MODEL
}

/// Whether the speech model is installed (`speech_model`): the processor's,
/// which one on the GPU falls back to where it's here.
pub fn is_here(models_root: &Path) -> bool {
    let spec = speech_model(models_root);
    is_installed(&model_dir(models_root, spec), spec)
}

/// The file that says the speech model isn't to be downloaded unasked
/// (`turn_down`), and why. It names no model, so one a later version uses
/// isn't either; Repair deletes it with the folder.
pub(crate) fn turned_down_mark(models_root: &Path) -> PathBuf {
    models_root.join("speech-model-canceled")
}

/// Why the speech model isn't downloaded unasked, if it isn't: empty, it was
/// canceled; else how its download failed, as `turn_down` was told.
pub fn turned_down(models_root: &Path) -> Option<String> {
    match fs::read(turned_down_mark(models_root)) {
        Ok(why) => Some(String::from_utf8_lossy(&why).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // There, and not to be read: canceled, say.
        Err(_) => Some(String::new()),
    }
}

/// Keeps, for later starts, that the speech model isn't to be downloaded
/// till it's asked for: it was canceled (`why` empty), or failed in a way
/// that trying again wouldn't mend (`why`, for the page to say).
pub fn turn_down(models_root: &Path, why: &str) -> std::io::Result<()> {
    fresh::write(&turned_down_mark(models_root), why)
}

/// Forgets that the speech model isn't to be downloaded unasked: it's asked
/// for, or here.
pub fn forget_turned_down(models_root: &Path) -> std::io::Result<()> {
    remove_mark(&turned_down_mark(models_root))
}

fn remove_mark(mark: &Path) -> std::io::Result<()> {
    match fs::remove_file(mark) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// The file that says the speech model's download was asked for and isn't
/// over, so the next start after a quit carries it on (`keep_asked`). Repair
/// deletes it with the folder.
pub(crate) fn asked_mark(models_root: &Path) -> PathBuf {
    models_root.join("speech-model-asked")
}

/// Whether the speech model's download was asked for and isn't over: it's
/// under way, or a quit cut it short.
pub fn was_asked(models_root: &Path) -> bool {
    asked_mark(models_root).is_file()
}

/// Keeps that the speech model was asked for, till its download is over.
pub fn keep_asked(models_root: &Path) -> std::io::Result<()> {
    fs::create_dir_all(models_root)?;
    fresh::write(&asked_mark(models_root), "")
}

/// Forgets that the speech model was asked for: it's in, or it failed or was
/// canceled.
pub fn forget_asked(models_root: &Path) -> std::io::Result<()> {
    remove_mark(&asked_mark(models_root))
}

/// Present with the expected sizes. Hashes are checked when downloading.
pub fn is_installed(dir: &Path, spec: &ModelSpec) -> bool {
    spec.files.iter().all(|f| fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.size))
}

/// Where `install` gathers the model's files before moving them into place.
pub(crate) fn staging_dir(models_root: &Path, spec: &ModelSpec) -> PathBuf {
    models_root.join(format!(".{}.partial", spec.id))
}

/// Downloads the model's files, verifying each. Files finished by an earlier,
/// interrupted attempt are kept, and the file it was downloading carries on
/// from the bytes it had (`net::download_resumable`): each is checked whole
/// before it's renamed into the staging folder, and from then on trusted by
/// its size. What this app may have left there of a file and doesn't carry
/// on from (another version's part file) goes, rather than into the model's
/// folder with the rest; anything else there is left as it is.
pub fn install(
    models_root: &Path,
    spec: &ModelSpec,
    cancel: &AtomicBool,
    on_progress: impl FnMut(Progress),
) -> Result<PathBuf> {
    // A test's own model comes from a host of the test's.
    #[cfg(any(test, feature = "testkit"))]
    if let Some(base) = crate::testkit::speech::base_of(models_root, spec) {
        return install_from(&base, models_root, spec, cancel, on_progress);
    }
    install_from(&base_url(), models_root, spec, cancel, on_progress)
}

/// `install`, from the server at `base`.
fn install_from(
    base: &str,
    models_root: &Path,
    spec: &ModelSpec,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<PathBuf> {
    let dest = model_dir(models_root, spec);
    if is_installed(&dest, spec) {
        return Ok(dest);
    }
    let staging = staging_dir(models_root, spec);
    fs::create_dir_all(&staging)?;
    // Where versions before 0.7.4 downloaded a file, and left what they had
    // if they quit meanwhile (`net::download_verified`'s part file).
    for file in spec.files {
        let _ = fs::remove_file(staging.join(file.name).with_extension("part"));
    }

    let total = spec.total_bytes();
    let mut done = 0;
    let parts = spec.files.len();
    for (i, file) in spec.files.iter().enumerate() {
        let part = i + 1;
        let path = staging.join(file.name);
        let size = file.size;
        if !fs::metadata(&path).is_ok_and(|m| m.len() == size) {
            let url = format!("{}/{}/{}", base.trim_end_matches('/'), spec.id, file.name);
            let step = format!("Downloading {} · {}", spec.name, file.name);
            net::download_resumable(&url, &path, size, file.sha256, cancel, |n| {
                on_progress(Progress::file(&step, n, Some(size)).within(done, Some(total), part, parts))
            })
            .with_context(|| format!("download {}", file.name))?;
        }
        // Whole now, but maybe finished by a version that didn't carry on
        // from this one's part.
        let _ = fs::remove_file(net::part_of(&path));
        let step = format!("{} matches its SHA‑256", file.name);
        on_progress(Progress::file(&step, size, Some(size)).within(done, Some(total), part, parts));
        done += size;
    }

    crate::place_folder(&staging, &dest, cancel)?;
    Ok(dest)
}

/// Bytes of `spec`'s files that `install` wouldn't download again: all of
/// them once installed; before that, the files its staging folder has whole
/// and what it has of the others.
pub fn downloaded(models_root: &Path, spec: &ModelSpec) -> u64 {
    if is_installed(&model_dir(models_root, spec), spec) {
        return spec.total_bytes();
    }
    let staging = staging_dir(models_root, spec);
    spec.files.iter().map(|f| net::had_of(&staging.join(f.name), f.size)).sum()
}

/// Bytes `install` still downloads of `spec`.
pub fn left(models_root: &Path, spec: &ModelSpec) -> u64 {
    spec.total_bytes().saturating_sub(downloaded(models_root, spec))
}

/// Deletes what an install of `spec` had downloaded so far (Cancel's).
pub fn discard(models_root: &Path, spec: &ModelSpec) -> std::io::Result<()> {
    crate::remove_folder(&staging_dir(models_root, spec))
}

/// Removes `spec`'s files, installed or on their way (`discard`).
pub fn uninstall(models_root: &Path, spec: &ModelSpec) -> std::io::Result<()> {
    discard(models_root, spec)?;
    crate::remove_folder(&model_dir(models_root, spec))
}

/// The models earlier versions used, by their folders' names: a model no
/// longer used is added here, for `remove_others`. The sherpa-onnx int8
/// release drops stretches of speech.
const EARLIER: [&str; 1] = ["sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"];

/// Whether an earlier version's speech model is here (`EARLIER`): its user
/// agreed to a download then, and this version's takes its place.
pub fn had_earlier(models_root: &Path) -> bool {
    EARLIER.iter().any(|id| models_root.join(id).is_dir())
}

/// Deletes the model dirs of earlier versions (`EARLIER`) that aren't in
/// `keep`. Any other folder there is the user's own. None when `models_root`
/// is a link to another folder (a junction on Windows too): other apps may
/// keep their models there.
pub fn remove_others(models_root: &Path, keep: &[&ModelSpec]) {
    if !fs::symlink_metadata(models_root).is_ok_and(|m| m.is_dir()) {
        return;
    }
    for id in EARLIER.into_iter().filter(|id| keep.iter().all(|s| s.id != *id)) {
        let _ = crate::remove_folder(&models_root.join(id));
    }
}

#[cfg(test)]
mod tests;
