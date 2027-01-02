//! The specs of `setup.rs`: the files in `tests/` that hold them, and what
//! they share: turns at the downloads' links, a computer's own programs,
//! what the page hears of an install, and the speech models as an install
//! leaves them. The hosts they
//! download from are the fake's, as every site's is (core testkit/net.rs
//! `Net::sites`): a download nothing answers is refused (404).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde_json::{Value, json};
use vodscribe_core::model::ModelSpec;
use vodscribe_core::testkit::eventually;

use super::*;
use crate::testkit::{TestApp, empty_file, install_model, on_the_path};

mod deno;
mod first_run;
mod gpu_add_on;
mod newer_tools;
mod settings;
mod storage;

/// A turn at the downloads' links. Their links are the same for every
/// test (a release's, a model's), and what a test serves or holds there
/// every test running sees, so the tests that serve or hold them take
/// turns.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

/// What Repair says while something else is at those parts, whichever it is
/// (setup.rs `clear_cache`).
const PARTS_BUSY: &str = "VODscribe is still downloading, updating or removing parts. Try again when it's done.";

/// The payloads of an event the page hears, from when this is made: the
/// kit's (`TestApp::heard`), kept as each is sent. Not a listener of
/// Tauri's, which hears an event sent while another thread's is being sent
/// (the jobs list's, as the add-on's install tells it) only once that one
/// is done, or at the next with a listener: a test read the progress before
/// the last of it, and failed (page.rs `sent`).
struct Heard<'a> {
    app: &'a TestApp,
    event: &'static str,
    from: usize,
}

impl<'a> Heard<'a> {
    fn of(app: &'a TestApp, event: &'static str) -> Self {
        Heard { app, event, from: app.heard(event).len() }
    }

    fn all(&self) -> Vec<Value> {
        self.app.heard(self.event).split_off(self.from)
    }

    fn last(&self) -> Option<Value> {
        self.all().last().cloned()
    }

    /// The first heard, once there is one: an install's end.
    fn first(&self) -> Value {
        eventually("it was heard", || !self.all().is_empty());
        self.all()[0].clone()
    }
}

/// Command `cmd`'s answer, with no arguments.
fn ask(app: &TestApp, cmd: &str) -> Result<Value, Value> {
    app.invoke(cmd, json!({}))
}

/// Model `spec`'s first `n` files, as an earlier try that was stopped
/// left them: whole, waiting in its folder for the rest. Each is the size
/// it's pinned to (`model::is_installed` goes by size; their bytes are
/// never read), and takes no room on the disk.
fn finished_before(models: &Path, spec: &ModelSpec, n: usize) -> PathBuf {
    let staging = models.join(format!(".{}.partial", spec.id));
    std::fs::create_dir_all(&staging).unwrap();
    for file in &spec.files[..n] {
        empty_file(&staging.join(file.name), file.size);
    }
    staging
}

/// Model `spec` as its install leaves it (`model::is_installed`).
fn installed(models: &Path, spec: &ModelSpec) {
    install_model(&vodscribe_core::model::model_dir(models, spec), spec);
}

/// The link model `spec`'s file `name` downloads from.
fn model_link(spec: &ModelSpec, name: &str) -> String {
    format!("https://dl.vodscribe.com/models/{}/{name}", spec.id)
}

#[test]
fn a_claim_holds_the_flag_and_says_it_isnt_an_install() {
    let install = Install::new();
    let claim = Claim::take(&install).expect("free");
    assert!(install.running() && install.held.load(Ordering::Relaxed) == CLAIMED);
    assert!(Claim::take(&install).is_none(), "one holder at a time");
    drop(claim);
    assert!(!install.running());
    // Held by an install (as spawn sets it), it isn't claimed.
    install.held.store(INSTALLING, Ordering::Relaxed);
    assert!(Claim::take(&install).is_none() && install.held.load(Ordering::Relaxed) == INSTALLING);
}
