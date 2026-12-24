//! The specs of a speech process that fails as a stretch is transcribed
//! (`transcribe`, `run_worker`): whose failure it was, one that hangs, and a
//! stop meanwhile. The process and ffmpeg are the kit's.

use std::sync::Arc;

use super::*;
use crate::testkit::tools::limit_for;
use crate::testkit::{Ffmpeg, Gate, Library, Media, TempDir, Worker, library, said};

/// What the VOD's note says when the card failed.
const CARD_FAILED: &str = "The graphics card ran into a problem, so the rest was transcribed with the processor.";

/// Three minutes of sound to transcribe, with the graphics card's speech
/// process, or the processor's once that fails. Each says who it is at 10 s
/// and at 130 s.
struct Job {
    lib: Library,
    vod: Vod,
    stretch: Stretch,
    ffmpeg: Ffmpeg,
    card: Worker,
    processor: Worker,
    _bin: TempDir,
}

/// How a transcription ended: what it told the user, and the lines there.
struct Ended {
    error: Option<anyhow::Error>,
    notices: Vec<String>,
    lines: Vec<String>,
}

impl Job {
    fn new() -> Self {
        let (lib, bin) = (Library::new(), TempDir::new("speech"));
        let vod = lib.add_file("Day 1.m4a", &Media::sound(180.0));
        let stretch = lib.db.request(vod.id, 0.0, None).unwrap();
        let worker = |name: &str, says: &str| {
            let worker = Worker::at(bin.join(name));
            worker.hears([said(10.0, says), said(130.0, says)].concat());
            worker
        };
        let (card, processor) = (worker("card", "The card's words."), worker("processor", "The processor's words."));
        let ffmpeg = Ffmpeg::at(bin.join("ffmpeg"));
        Job { lib, vod, stretch, ffmpeg, card, processor, _bin: bin }
    }

    /// Transcribes on a thread of its own, since what it waits for may never
    /// come; with the processor to go on with, if it has one.
    fn begins(self, has_processor: bool, cancel: &Arc<AtomicBool>) -> mpsc::Receiver<Ended> {
        let (tx, rx) = mpsc::channel();
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            let mut job = self;
            let spec = |worker: &Worker, model: &crate::model::ModelSpec, provider| WorkerSpec {
                program: worker.path().into(),
                model_id: model.id,
                model_dir: "model".into(),
                provider,
                batch: 1,
                lib_dirs: Vec::new(),
            };
            let transcription = Transcription {
                worker: spec(&job.card, &crate::model::GPU_MODEL, "cuda"),
                fallback: has_processor.then(|| spec(&job.processor, &crate::model::CPU_MODEL, "cpu")),
            };
            let audio = Audio { path: job.vod.source_path.clone().unwrap().into(), offset: 0.0 };
            let mut notices = Vec::new();
            let result = transcribe(
                &mut job.lib.db,
                &job.vod,
                &job.stretch,
                job.ffmpeg.path(),
                &audio,
                &transcription,
                &cancel,
                &mut |_, _| {},
                &mut |notice| notices.push(notice),
            );
            let lines = job.lib.db.segments(job.vod.id).unwrap().into_iter().map(|line| line.text).collect();
            let _ = tx.send(Ended { error: result.err(), notices, lines });
        });
        rx
    }
}

fn ended(job: &mpsc::Receiver<Ended>) -> Ended {
    job.recv_timeout(Duration::from_secs(20)).expect("still waiting for what may never come")
}

fn never() -> Arc<AtomicBool> {
    Arc::default()
}

/// "Used if `worker` itself fails, e.g. the GPU runs out of memory"
/// (`Transcription::fallback`): the processor goes on from there, and the
/// VOD's note says so.
#[test]
fn a_graphics_card_that_fails_leaves_the_rest_to_the_processor() {
    let job = Job::new();
    job.card.fails_at(90.0, "error: CUDA out of memory");
    let went = ended(&job.begins(true, &never()));
    assert!(went.error.is_none(), "{:?}", went.error);
    assert_eq!(went.notices, [CARD_FAILED]);
    assert_eq!(went.lines.last().unwrap(), "The processor's words.");
}

/// "One that says nothing for `SILENCE` is stopped", and "isn't waited for
/// past `STOPPING`" (`run_worker`): a card whose driver hangs, past any
/// signal, is one that failed.
#[test]
fn a_graphics_card_that_hangs_leaves_the_rest_to_the_processor() {
    let (job, driver) = (Job::new(), Gate::new());
    job.card.hangs(&driver);
    limit_for(job.card.path(), Duration::from_millis(500));
    let went = ended(&job.begins(true, &never()));
    assert!(went.error.is_none(), "{:?}", went.error);
    assert_eq!(went.notices, [CARD_FAILED]);
    assert_eq!(went.lines.last().unwrap(), "The processor's words.");
    driver.open();
}

/// With nothing to go on with, one that hangs fails its request, which says
/// so, and lets the next be transcribed.
#[test]
fn a_speech_process_that_hangs_fails_its_request_saying_so() {
    let (job, stuck) = (Job::new(), Gate::new());
    job.card.hangs(&stuck);
    limit_for(job.card.path(), Duration::from_millis(500));
    let went = ended(&job.begins(false, &never()));
    let error = went.error.expect("done, with half of it not transcribed").to_string();
    assert_eq!(error, "The speech model stopped answering. Try again: it carries on from where it stopped.");
    stuck.open();
}

/// "as a stop asked for (`cancel`) stops it; either way it isn't waited for
/// past `STOPPING`" (`run_worker`): Pause and Cancel are heard while the
/// speech process hangs, even past any signal.
#[test]
fn a_stop_is_heard_while_the_speech_process_hangs() {
    let (job, driver, stop) = (Job::new(), Gate::new(), never());
    job.card.hangs(&driver);
    limit_for(job.card.path(), Duration::from_secs(2));
    let job = job.begins(true, &stop);
    driver.reached();
    stop.store(true, Ordering::Relaxed);
    let went = ended(&job);
    assert!(went.error.is_some_and(|e| crate::is_canceled(&e)));
    assert_eq!(went.notices, [""; 0]);
    driver.open();
}

/// "given up once `cancel` is set (`Canceled`)" (`local::codecs_until`):
/// Pause and Cancel are heard while ffmpeg waits for the file, on a drive
/// that's gone.
#[test]
fn a_stop_is_heard_while_the_files_drive_hangs() {
    let (job, drive, stop) = (Job::new(), Gate::new(), never());
    job.ffmpeg.holds_details(&drive);
    let job = job.begins(true, &stop);
    drive.reached();
    stop.store(true, Ordering::Relaxed);
    assert!(ended(&job).error.is_some_and(|e| crate::is_canceled(&e)));
    drive.open();
}

/// "as it isn't for the audio's failure" (`WorkerFailed`): a file that can't
/// be read on (its drive unplugged) says so, once, and nothing of the card.
#[test]
fn audio_that_cant_be_read_is_not_blamed_on_the_graphics_card() {
    let job = Job::new();
    job.card.loses_audio_at(90.0, "error: ffmpeg failed: Day 1.m4a: Input/output error");
    let went = ended(&job.begins(true, &never()));
    assert_eq!(went.notices, [""; 0]);
    let error = went.error.expect("done, with half of it not transcribed").to_string();
    assert_eq!(error, "error: ffmpeg failed: Day 1.m4a: Input/output error");
}

/// "nor the library's" (`WorkerFailed`): a library that takes no lines (the
/// disk full) is the reason said, and nothing of the card.
#[test]
fn a_library_that_takes_no_lines_is_not_blamed_on_the_graphics_card() {
    let job = Job::new();
    library::beside(&job.lib.paths.db())
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON segments
             BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
        )
        .unwrap();
    let went = ended(&job.begins(true, &never()));
    assert_eq!(went.notices, [""; 0]);
    let error = format!("{:#}", went.error.expect("done, with none of its lines written"));
    assert!(error.contains("database or disk is full"), "{error}");
}

/// "or a stop" (`WorkerFailed`): a request gone as it was transcribed, its
/// VOD removed, ends there, and nothing is said of the card.
#[test]
fn a_request_gone_meanwhile_is_not_blamed_on_the_graphics_card() {
    let (job, gate) = (Job::new(), Gate::new());
    job.card.holds(&gate);
    let (db, id) = (job.lib.paths.db(), job.stretch.id);
    let job = job.begins(true, &never());
    gate.reached();
    assert_eq!(library::beside(&db).execute("DELETE FROM stretches WHERE id = ?1", [id]).unwrap(), 1);
    gate.open();
    let went = ended(&job);
    assert_eq!(went.notices, [""; 0]);
    assert!(went.error.is_some_and(|e| crate::is_canceled(&e)));
}
