//! A quit with every queue at work: each job carries on at the next start,
//! beside the others, and none is recorded as failed. Each queue's own
//! carrying on, alone, is start.rs's, its order resume.rs's, and the GPU
//! add-on's addon.rs's; here they all stop and start at once, on one library
//! whose jobs share numbers (a VOD and a clip may both be 3).

use serde_json::{Value, json};
use vodscribe_core::db::{ChatStatus, ClipStatus, Db, Status};
use vodscribe_core::settings::ClipEncoding;
use vodscribe_core::stretches::Transcribed;
use vodscribe_core::testkit::{Addon, Gate, Media, eventually, yt_dlp};

use super::hears;
use crate::testkit::{Folder, TestApp};

/// What the file being transcribed says, (second, text): a line in the
/// first minute, written before the quit, and one after it.
const SAID: [(f64, &str); 2] = [(10.0, "The Eagle has landed."), (100.0, "One small step.")];

/// A job in each queue, by what it's of.
struct Work {
    /// A clip being cut.
    clip: i64,
    /// An edit waiting to be rendered after it.
    edit: i64,
    /// A file being transcribed, its first minute's lines written.
    transcribing: i64,
    /// A site's VOD whose sound is downloading, to transcribe all of it.
    downloading: i64,
    /// A VOD whose video is downloading, to keep.
    keeping: i64,
    /// A VOD of which an opened edit's footage (1:00–1:30) is downloading.
    footage: i64,
    /// A VOD whose chat is downloading, its messages at this link.
    chat: i64,
    chat_url: String,
    /// A VOD removed, its transcript erased and the rest of it not yet.
    removed: i64,
    /// The GPU add-on's pack, its third file partway.
    addon: Addon,
    /// What clips and edits are made as (`Db::edits` asks).
    encoding: ClipEncoding,
}

/// Transcribe asked for all of VOD `vod`: the request's id.
fn transcribe(app: &TestApp, vod: i64) -> i64 {
    let asked = app.invoke("transcribe_stretch", json!({ "vodId": vod, "start": 0.0, "end": null })).unwrap();
    asked["id"].as_i64().unwrap()
}

/// The chat replay the site has.
fn chat() -> Vec<String> {
    vec![yt_dlp::chat_line(5.0, "@ada", "hi"), yt_dlp::chat_line(9.0, "@bo", "o7")]
}

/// Everything the library says failed.
fn failures(db: &Db, encoding: ClipEncoding) -> Vec<String> {
    let mut failed = Vec::new();
    for vod in db.listed_vods().unwrap() {
        let title = &vod.info.title;
        for request in db.requests(vod.id).unwrap() {
            if request.status == Status::Error || request.error.is_some() {
                failed.push(format!("transcribing {title}: {:?}", request.error));
            }
        }
        if vod.chat == ChatStatus::Failed {
            failed.push(format!("the chat of {title}: {:?}", vod.chat_error));
        }
        for clip in db.clips(vod.id).unwrap() {
            if clip.status == ClipStatus::Error || clip.error.is_some() {
                failed.push(format!("clip {}: {:?}", clip.id, clip.error));
            }
        }
    }
    for edit in db.edits(encoding).unwrap() {
        if edit.status == ClipStatus::Error || edit.error.is_some() {
            failed.push(format!("edit {}: {:?}", edit.id, edit.error));
        }
    }
    failed
}

impl Work {
    /// An app with a job of each queue begun and held partway.
    fn begun() -> (TestApp, Work) {
        let app = TestApp::new();
        let file = app.add_video_file("Day 3.mp4", 60.0).id;
        let transcribing = app.add_video_file("A talk.mp4", 600.0).id;
        let removed = app.add_video_file("Day 4.mp4", 60.0).id;
        app.says(removed, 12.0, "Said in the one removed.");
        let site = |id: &str, title: &str| app.add_site_vod("youtube", id, title, 600.0);
        let downloading = site("noa29qsTc4g", "Day 5").id;
        let keeping = site("dQw4w9WgXcQ", "Day 6").id;
        let footage = site("jNQXAC9IVRw", "Day 7").id;
        let with_chat = site("aqz-KE-bpKQ", "Day 8");
        let edit = app.edit_of(&[(file, 10.0, 20.0)]);
        let opened = app.edit_of(&[(footage, 60.0, 90.0)]);

        hears(&app, &SAID);
        let gate = Gate::new();
        app.worker().holds(&gate);
        transcribe(&app, transcribing);
        gate.reached();
        eventually("its first minute written", || {
            app.db().requests(transcribing).unwrap().iter().any(|s| s.reached.is_some())
        });

        // Each download held at a gate of its own, so each is known to have
        // begun; what's held already stays at its own.
        let gate = Gate::new();
        app.yt_dlp.holds(&gate);
        transcribe(&app, downloading);
        gate.reached();
        let gate = Gate::new();
        app.yt_dlp.holds(&gate);
        app.invoke("keep_video", json!({ "id": keeping })).unwrap();
        gate.reached();
        let gate = Gate::new();
        app.yt_dlp.holds(&gate);
        app.with_screen();
        let _ = app.invoke("player_open_edit", json!({ "id": opened, "at": 0.0, "play": false }));
        gate.reached();
        app.yt_dlp.serves_chat(&with_chat.info.url, chat());
        let gate = Gate::new();
        app.yt_dlp.holds_chat(&gate);
        app.fetches_chats();
        gate.reached();

        let addon = app.addon();
        addon.served_by(&app.net);
        let gate = Gate::new();
        app.net.holds_partway(&addon.files()[2].0, 1_000, &gate);
        app.invoke("install_gpu_pack", json!({})).unwrap();
        gate.reached();

        let gate = Gate::new();
        app.holds_erasures(&gate);
        app.invoke("delete_vod", json!({ "id": removed })).unwrap();
        gate.reached();

        let gate = Gate::new();
        app.ffmpeg.holds_at(0.5, &gate);
        let clip = app.add_clip(file, "0:30", "0:40").unwrap().id;
        gate.reached();
        app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
        assert_eq!(app.state().clips.listed(), (Some(clip), vec![edit]));

        let encoding = crate::edits::made_now(app.handle());
        let (chat, chat_url) = (with_chat.id, with_chat.info.url);
        let work =
            Work { clip, edit, transcribing, downloading, keeping, footage, chat, chat_url, removed, addon, encoding };
        (app, work)
    }

    /// The library an app ended on in `folder` says nothing failed.
    fn left_unfailed(&self, folder: &Folder) {
        let db = Db::open_in(&folder.paths()).unwrap();
        assert_eq!(failures(&db, self.encoding), Vec::<String>::new());
    }

    /// Starts the app on `folder`, where every job is let run to its end:
    /// each is done, and nothing failed on the way.
    fn carried_on(&self, folder: Folder) -> TestApp {
        let start = Gate::new();
        folder.holds_worker_start(&start);
        let app = TestApp::on_with(folder, |fakes| {
            fakes.yt_dlp.serves_chat(&self.chat_url, chat());
            self.addon.served_by(fakes.net);
        });
        hears(&app, &SAID);
        start.open();
        app.fetches_chats();
        let vod = |id: i64| app.db().vod(id).unwrap().unwrap();

        let clip = app.made(self.clip);
        assert_eq!((clip.status, clip.error), (ClipStatus::Ready, None));
        eventually("the edit rendered", || {
            app.db().edit(self.edit, self.encoding).unwrap().is_some_and(|e| e.status == ClipStatus::Ready)
        });
        for id in [self.transcribing, self.downloading] {
            eventually(&format!("{} transcribed", vod(id).info.title), || !crate::vods::busy(vod(id).status));
            assert_eq!((vod(id).status, vod(id).transcribed), (Status::Done, Transcribed::All), "{:?}", vod(id).error);
            // Carried on, not written twice over what came before the quit.
            let lines: Vec<_> = app.db().lines(id).unwrap().into_iter().map(|l| (l.start, l.text)).collect();
            assert_eq!(lines, SAID.map(|(at, text)| (at, text.to_string())));
        }
        eventually("the video kept", || vod(self.keeping).media);
        eventually("the edit's footage here", || {
            let db = app.db();
            crate::footage::find(app.handle(), &db, self.footage, 60.0, 90.0).is_some()
        });
        eventually("the chat fetched", || vod(self.chat).chat == ChatStatus::Done);
        assert_eq!(app.db().chat(self.chat).unwrap().len(), chat().len());
        eventually("the removed VOD erased", || app.db().vod(self.removed).unwrap().is_none());
        eventually("the add-on installed", || app.invoke("gpu_status", json!({})).unwrap()["installed"] == true);

        assert_eq!(failures(&app.db(), self.encoding), Vec::<String>::new());
        for event in ["video-progress", "footage"] {
            let failed: Vec<Value> = app.heard(event).into_iter().filter(|e| e["error"].is_string()).collect();
            assert_eq!(failed, Vec::<Value>::new(), "{event}");
        }
        assert!(!app.heard("gpu-done").iter().any(Value::is_string), "{:?}", app.heard("gpu-done"));
        app
    }
}

/// A quit, or a crash, with a job under way in every queue records none of
/// them as failed, and the next start carries each on to its end (lib.rs
/// `quit`: "The library's writes stop first, so the jobs whose processes
/// stop don't record that as a failure: they carry on at the next start as
/// after any quit"; CHANGELOG.md, 0.7.4: "Unfinished work resumes after a
/// restart", "The GPU add-on carries on after a restart"). A file received
/// whole from another app's drop, which the end came before adding, is added
/// beside them.
#[test]
fn a_quit_with_a_job_in_every_queue_fails_none_and_each_carries_on() {
    for quit in [true, false] {
        let (app, work) = Work::begun();
        let folder = if quit { app.quit() } else { app.kill() };
        work.left_unfailed(&folder);
        let arrived = folder.paths().received_incoming().join("Day 9.mp4");
        std::fs::create_dir_all(arrived.parent().unwrap()).unwrap();
        let mut media = Media::video(60.0);
        let video = media.video.as_mut().unwrap();
        (video.width, video.height) = (64, 36);
        media.write(&arrived);
        let app = work.carried_on(folder);
        eventually("the file received added", || {
            app.db().listed_vods().unwrap().iter().any(|v| v.info.title == "Day 9")
        });
    }
}

/// A second quit, just as the next start has taken the jobs up again, loses
/// none either: they carry on "as after any quit" (lib.rs `quit`). What the
/// first start tidied or read of each (the part files, the places in line)
/// is still there, or made again, for the second.
#[test]
fn a_quit_just_as_the_jobs_carry_on_loses_none_of_them() {
    let (app, work) = Work::begun();
    let folder = app.quit();
    let start = Gate::new();
    folder.holds_worker_start(&start);
    let [cut, download, pack, speech] = std::array::from_fn(|_| Gate::new());
    let app = TestApp::on_with(folder, |fakes| {
        fakes.ffmpeg.holds_at(0.5, &cut);
        fakes.yt_dlp.holds(&download);
        work.addon.served_by(fakes.net);
        fakes.net.holds_partway(&work.addon.files()[2].0, 2_000, &pack);
    });
    hears(&app, &SAID);
    app.worker().holds(&speech);
    start.open();
    // Every download waits at the one gate: none is done, whichever have begun.
    for gate in [&cut, &download, &pack, &speech] {
        gate.reached();
    }
    let folder = app.quit();
    work.left_unfailed(&folder);
    work.carried_on(folder);
}

/// Each queue's line is its own after a quit, though the jobs were asked for
/// in turn across the queues and those of two queues share their numbers
/// (CHANGELOG.md, 0.7.4: "Unfinished work resumes in the order asked. Resume
/// and Retry put a job last."; core asked.rs `in_asked_order`: a queue's
/// start gives places to its own jobs, and takes away only its own). The
/// same two VODs are transcribed in one order and their videos kept in the
/// other.
#[test]
fn queues_asked_in_turn_each_keep_their_own_order_across_a_quit() {
    let folder = Folder::new();
    folder.holds_worker_start(&Gate::new());
    let app = TestApp::on(folder);
    let file = app.add_video_file("Day 3.mp4", 60.0).id;
    let a = app.add_site_vod("youtube", "noa29qsTc4g", "Day 5", 600.0).id;
    let b = app.add_site_vod("youtube", "dQw4w9WgXcQ", "Day 6", 600.0).id;
    let edit = app.edit_of(&[(file, 10.0, 20.0)]);
    let (cut, download) = (Gate::new(), Gate::new());
    app.ffmpeg.holds_at(0.5, &cut);
    app.yt_dlp.holds(&download);
    let keep = |id: i64| app.invoke("keep_video", json!({ "id": id })).unwrap();

    let first = app.add_clip(file, "0:01", "0:02").unwrap().id;
    cut.reached();
    let of_a = transcribe(&app, a);
    keep(a);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let of_b = transcribe(&app, b);
    keep(b);
    assert!([a, b].contains(&of_a) || [a, b].contains(&of_b), "no VOD and request share a number");
    download.reached();
    let last = app.add_clip(file, "0:30", "0:32").unwrap().id;
    // Resumed, the first asked goes last.
    app.invoke("pause_vod", json!({ "id": a })).unwrap();
    app.invoke("resume_vod", json!({ "id": a })).unwrap();

    let folder = app.quit();
    folder.holds_worker_start(&Gate::new());
    let (cut, download) = (Gate::new(), Gate::new());
    let app = TestApp::on_with(folder, |fakes| {
        fakes.ffmpeg.holds_at(0.5, &cut);
        fakes.yt_dlp.holds(&download);
    });
    cut.reached();
    download.reached();
    assert_eq!(app.state().clips.listed(), (Some(first), vec![edit, last]), "clips and edits");
    assert_eq!(app.invoke("video_downloads", json!({})).unwrap(), json!([a, b]), "kept videos");
    let transcriptions: Vec<i64> = std::iter::from_fn(|| {
        let db = app.db();
        let id = db.next_stretch(Status::Queued, false).unwrap().map(|(_, s)| s.id)?;
        db.set_stretch_status(id, Status::Done, 1.0, None).unwrap();
        Some(id)
    })
    .collect();
    assert_eq!(transcriptions, [of_b, of_a], "transcriptions");
}
