//! A fake `nvidia-smi`, the NVIDIA driver's tool, which the app asks for the
//! graphics card and its free memory (`gpu::detect`). It answers the query
//! the app makes with the card the test says the computer has, as one CSV
//! line; with none, as the tool does on a computer whose driver finds none
//! ("No devices were found", exit 6), or not at all, as it does when the
//! driver hangs (`hangs`). It's found on the PATH a test gives the app
//! (`tools::path_for`), so it's an executable file there.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::tools::{self, Fake, Gate, Run};

/// The fake `nvidia-smi` in a folder, faked until it's dropped.
pub struct NvidiaSmi {
    fake: Fake,
    card: Arc<Mutex<Option<Card>>>,
    hung: Arc<Mutex<Option<Gate>>>,
    asked: Arc<AtomicUsize>,
}

/// A graphics card, as `nvidia-smi` names it and counts its memory.
#[derive(Clone)]
struct Card {
    name: String,
    total_mb: u64,
    free_mb: u64,
}

impl NvidiaSmi {
    /// Fakes `nvidia-smi` in `dir`, on a computer with no card till told.
    pub fn in_dir(dir: &Path) -> Self {
        let card: Arc<Mutex<Option<Card>>> = Arc::default();
        let has = card.clone();
        let (hung, asked) = (Arc::<Mutex<Option<Gate>>>::default(), Arc::<AtomicUsize>::default());
        let (hangs, runs) = (hung.clone(), asked.clone());
        let path: PathBuf = dir.join(format!("nvidia-smi{}", std::env::consts::EXE_SUFFIX));
        let fake = tools::fake(&path, move |run| {
            runs.fetch_add(1, Ordering::Relaxed);
            let hung = hangs.lock().unwrap().clone();
            if let Some(driver) = hung {
                driver.wait();
            }
            answer(run, has.lock().unwrap().clone())
        });
        // Found on a PATH only as a program it may run.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        NvidiaSmi { fake, card, hung, asked }
    }

    pub fn path(&self) -> &Path {
        self.fake.path()
    }

    /// The computer has card `name`, with `total_mb` of memory, `free_mb`
    /// of it free.
    pub fn shows(&self, name: &str, total_mb: u64, free_mb: u64) {
        *self.card.lock().unwrap() = Some(Card { name: name.into(), total_mb, free_mb });
    }

    /// From now the driver hangs, and it with it: it neither answers nor
    /// ends, stopped or not, till `driver` opens.
    pub fn hangs(&self, driver: &Gate) {
        *self.hung.lock().unwrap() = Some(driver.clone());
    }

    /// How many times it's been run.
    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }
}

fn answer(run: &mut Run, card: Option<Card>) -> i32 {
    if !run.args().iter().any(|a| a.starts_with("--query-gpu=")) {
        run.err("fake nvidia-smi: nothing it knows was asked\n");
        return 2;
    }
    match card {
        Some(card) => {
            run.out(&format!("{}, {}, {}\n", card.name, card.total_mb, card.free_mb));
            0
        }
        None => {
            run.out("No devices were found\n");
            6
        }
    }
}
