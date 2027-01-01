//! The app kit's own specs: the app starts on its fakes, and again on the
//! library of one that quit or was killed; its commands are reached as the
//! page reaches them; what it says and asks is heard; a drag out of the
//! window ends where the test lets it go, and a drop onto it is received
//! as the test gives it; it finds only the programs the test gives it; and
//! its screen is the test's.

use serde_json::json;
use tauri::Listener;

use super::*;

#[test]
fn the_app_starts_on_an_empty_library_of_its_own() {
    let app = TestApp::new();
    assert!(app.db().vods().unwrap().is_empty());
    assert!(app.paths().root.starts_with(std::env::temp_dir()));
    assert_eq!(app.invoke("list_vods", json!({})), Ok(json!([])));
}

#[test]
fn commands_are_reached_by_name_with_the_pages_arguments() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    assert_eq!(app.invoke("list_clips", json!({ "vodId": vod.id })), Ok(json!([])));
    let refused = app.invoke("add_clip", json!({ "vodId": vod.id, "start": 20.0, "end": 10.0 }));
    assert!(refused.is_err(), "{refused:?}");
    assert!(app.invoke("list_clips", json!({ "vod": vod.id })).is_err(), "an argument by another name");
}

#[test]
fn a_clip_made_through_the_kit_is_cut_by_the_fake_ffmpeg() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let media = app.clip_media(&clip);
    assert_eq!(media.cut_from.map(|(file, _)| file), vod.source_path);
    assert!(app.heard("clip").iter().any(|c| c["id"] == clip.id && c["status"] == "ready"), "{:?}", app.heard("clip"));
}

#[test]
fn the_desktop_hears_what_its_shown() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
    let shown = app.desktop().shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(Media::read(&shown[0]), Some(app.clip_media(&clip)), "the clip's file, under its name");
}

/// What the app sends is heard as it's sent, in order: also while another
/// thread's event (the jobs list's) is still being heard, which Tauri's
/// listeners would hear only once that one is done.
#[test]
fn an_event_sent_while_another_is_being_heard_is_heard_once_sent() {
    let app = TestApp::new();
    let gate = Gate::new();
    // Held while it's heard: this one list, not one of the app's own.
    let list = json!([{ "kind": "receive", "label": "Day 3.mp4" }]);
    let held = gate.clone();
    let wanted = list.to_string();
    app.handle().listen_any("jobs", move |e| {
        if e.payload() == wanted {
            held.wait();
        }
    });
    let (handle, sent) = (app.handle().clone(), list.clone());
    let jobs = std::thread::spawn(move || crate::page::emit(&handle, "jobs", sent));
    gate.reached();
    crate::page::emit(app.handle(), "vod", json!({ "id": 1 }));
    crate::page::emit(app.handle(), "vod", json!({ "id": 2 }));
    let heard = (app.heard("jobs").contains(&list), app.heard("vod"));
    gate.open();
    jobs.join().unwrap();
    assert_eq!(heard, (true, vec![json!({ "id": 1 }), json!({ "id": 2 })]));
}

/// A send held (`TestApp::holds_sent`) is heard, its sender waiting till the
/// gate opens; only the first the test asks for, and others are sent
/// meanwhile. A test that fails with one held ends.
#[test]
fn a_send_held_is_heard_and_its_sender_waits() {
    let app = TestApp::new();
    let gate = Gate::new();
    app.holds_sent("vod", |vod| vod["id"] == 2, &gate);
    crate::page::emit(app.handle(), "vod", json!({ "id": 1 }));
    let handle = app.handle().clone();
    let sending = std::thread::spawn(move || crate::page::emit(&handle, "vod", json!({ "id": 2 })));
    gate.reached();
    crate::page::emit(app.handle(), "vod", json!({ "id": 2 }));
    assert_eq!(app.heard("vod"), [json!({ "id": 1 }), json!({ "id": 2 }), json!({ "id": 2 })]);
    assert!(!sending.is_finished(), "its sender went on");
    gate.open();
    sending.join().unwrap();
    ends_failed(|| {
        let app = TestApp::new();
        let vod = app.add_site_vod("rumble", "v1", "A talk", 60.0);
        let over = Gate::new();
        app.holds_sent("video-progress", |v| v["progress"].is_null(), &over);
        app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
        over.reached();
        panic!("a test failing while a send is held");
    });
}

/// How much of the disk the file at `path` takes, in bytes.
fn room_taken(path: &std::path::Path) -> u64 {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::blocks(&path.metadata().unwrap()) * 512;
    #[cfg(windows)]
    {
        let name = windows::core::HSTRING::from(path);
        let mut high = 0;
        // SAFETY: a file's name, and where to write its size's upper half.
        let low = unsafe { windows::Win32::Storage::FileSystem::GetCompressedFileSizeW(&name, Some(&mut high)) };
        (u64::from(high) << 32) | u64::from(low)
    }
}

/// The speech model the kit installs is as long as the real one and takes
/// no room on the disk (testkit.rs `empty_file`), and it goes with the test:
/// nothing of it is left in the system's temporary folder.
#[test]
fn the_kits_speech_model_takes_no_room_and_goes_with_its_test() {
    use vodscribe_core::model::{self, CPU_MODEL};
    let app = TestApp::new();
    app.worker();
    let dir = app.paths().model_dir();
    assert!(model::is_installed(&dir, &CPU_MODEL));
    for file in CPU_MODEL.files {
        let taken = room_taken(&dir.join(file.name));
        assert!(taken < 1 << 20, "{} takes {taken} bytes", file.name);
    }
    drop(app);
    assert!(!dir.exists(), "left after its test");
    let (model, ours) = (format!("model-{}", CPU_MODEL.id), std::process::id().to_string());
    let left: Vec<_> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(&model) && name.ends_with(&ours))
        .collect();
    assert_eq!(left, Vec::<String>::new(), "left in the temporary folder");
}

#[test]
fn times_are_read_as_a_clock_shows_them() {
    assert_eq!(at("0:10"), 10.0);
    assert_eq!(at("1:02:03.5"), 3723.5);
    assert_eq!(at("75"), 75.0);
}

#[test]
fn a_clip_of_a_sites_vod_is_cut_from_footage_the_fake_site_serves() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "The test video", 600.0);
    let clip = app.make_clip(vod.id, "1:00", "1:10");
    let (from, start) = app.clip_media(&clip).cut_from.unwrap();
    assert_eq!(from, vod.info.url);
    assert!((start - 60.0).abs() < 0.01, "{start}");
    assert_eq!(app.clips(vod.id).iter().map(|c| c.id).collect::<Vec<_>>(), [clip.id]);
}

#[test]
fn the_desktop_hears_what_its_asked_to_open() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.invoke("open_file", json!({ "id": vod.id })).unwrap();
    assert_eq!(app.desktop().opened(), [std::path::PathBuf::from(vod.source_path.unwrap())]);
}

/// Runs `test`, which fails, on a thread of its own: it ends, failed, and
/// its app with it, rather than waiting on a job its app is closing.
fn ends_failed(test: impl FnOnce() + Send + 'static) {
    struct Ended(std::sync::mpsc::Sender<()>);
    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (ended, done) = std::sync::mpsc::channel();
    let failing = std::thread::spawn(move || {
        // Dropped last, once the app is.
        let _ended = Ended(ended);
        test();
    });
    assert!(done.recv_timeout(vodscribe_core::testkit::WAIT).is_ok(), "the app's end hung");
    assert!(failing.join().is_err(), "the test failed");
}

/// A test that fails while a fake is held at a gate it never opens ends,
/// failed, rather than waiting on the job its app is closing.
#[test]
fn a_test_failing_with_a_fake_held_ends() {
    ends_failed(|| {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let halfway = vodscribe_core::testkit::Gate::new();
        app.ffmpeg.holds_at(0.5, &halfway);
        app.add_clip(vod.id, "0:10", "0:20").unwrap();
        halfway.reached();
        panic!("a test failing while ffmpeg is held");
    });
}

/// A test that fails while the GPU add-on's download is held at the
/// network ends, failed, too: a cancel doesn't reach a request held there,
/// so the app's end lets go of the network's holds before it waits for the
/// download (testkit.rs, `TestApp`'s drop: "The network's holds too").
#[test]
fn a_test_failing_with_the_add_ons_download_held_ends() {
    ends_failed(|| {
        let app = TestApp::new();
        let addon = app.addon();
        addon.served_by(&app.net);
        let asked = Gate::new();
        app.net.holds(&addon.files()[0].0, &asked);
        app.invoke("install_gpu_pack", json!({})).unwrap();
        asked.reached();
        panic!("a test failing while the add-on's download is held");
    });
}

/// An app started again on the folder of one that quit has its library as
/// it was: its VODs, its clips and their files.
#[test]
fn a_restarted_app_has_its_library() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let media = app.clip_media(&clip);
    let root = app.paths().root;
    let app = TestApp::on(app.quit());
    assert_eq!(app.paths().root, root);
    assert_eq!(app.db().vods().unwrap().iter().map(|v| v.id).collect::<Vec<_>>(), [vod.id]);
    let again = app.clip(clip.id).unwrap();
    assert_eq!((again.start, again.end, again.status), (clip.start, clip.end, ClipStatus::Ready));
    assert_eq!(app.clip_media(&again), media);
}

/// Clips left unmade when the app stopped, one being made and one waiting,
/// are made when it starts again, whether it quit or was killed
/// (clips.rs `Cutter::run`: "beginning with the clips left unfinished when
/// the app last stopped").
#[test]
fn clips_left_unmade_are_made_when_the_app_starts_again() {
    for end in [TestApp::quit, TestApp::kill] {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let halfway = vodscribe_core::testkit::Gate::new();
        app.ffmpeg.holds_at(0.5, &halfway);
        let cutting = app.add_clip(vod.id, "0:10", "0:20").unwrap();
        let waiting = app.add_clip(vod.id, "0:30", "0:40").unwrap();
        halfway.reached();
        let app = TestApp::on(end(app));
        for clip in [cutting, waiting] {
            let made = app.made(clip.id);
            let (_, from) = app.clip_media(&made).cut_from.unwrap();
            assert!((from - clip.start).abs() < 0.01, "clip {}: cut from {from}", clip.id);
        }
    }
}

/// A made clip dragged out and let go on another app is given to it: its
/// file, under the name the drag offered.
#[test]
fn a_drag_let_go_on_an_app_hands_it_the_clips_file() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    assert_eq!(app.drag_out(&[clip.id]), Ok(json!(true)));
    let drag = app.drags().last();
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    let ended = app.drag_ended();
    assert_eq!((ended["drag"].clone(), ended["delivered"].clone()), (json!(1), json!(true)), "{ended}");
    let given = drag.given();
    assert_eq!(given.len(), 1);
    assert_eq!(given[0].file_name().unwrap().to_string_lossy(), drag.names()[0]);
    assert_eq!(Media::read(&given[0]), Some(app.clip_media(&clip)));
    assert_eq!(drag.file_types(), ["public.mpeg-4"]);
    // With no picture from the page, the clip's own.
    assert_eq!(drag.image(), std::fs::read(crate::clips::thumb_path(app.handle(), clip.id)).unwrap());
}

/// A drag called off (Escape), or brought back to the window, gives
/// nothing, and the page hears only that it's over.
#[test]
fn a_drag_called_off_or_brought_back_gives_nothing() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    for to in [LetGo::CalledOff, LetGo::Back] {
        app.drag_out(&[clip.id]).unwrap();
        let drag = app.drags().last();
        drag.let_go(to);
        let ended = app.drag_ended();
        assert_eq!((ended["delivered"].clone(), ended["failed"].clone()), (json!(false), Value::Null), "{ended}");
        assert!(drag.given().is_empty());
    }
}

/// A drag let go on nothing gives nothing.
#[test]
fn a_drag_let_go_on_nothing_gives_nothing() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.drag_out(&[clip.id]).unwrap();
    let drag = app.drags().last();
    drag.let_go(LetGo::Nowhere);
    let ended = app.drag_ended();
    assert_eq!((ended["delivered"].clone(), ended["finished_only"].clone()), (json!(false), json!(false)), "{ended}");
    assert!(drag.given().is_empty());
}

/// A drag whose button came up before it could begin isn't begun, and
/// that's no error (clips.rs `began`).
#[test]
fn a_drag_whose_button_came_up_first_is_not_begun() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.drags().releases_early();
    assert_eq!(app.drag_out(&[clip.id]), Ok(json!(false)));
    assert_eq!(app.drags().begun(), 0);
}

/// A clip still being made, let go on an app that takes finished files
/// only, gives it none, and the page hears which app it was.
#[test]
fn an_app_taking_finished_files_only_gets_none_of_a_clip_being_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = vodscribe_core::testkit::Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    assert_eq!(app.drag_out(&[clip.id]), Ok(json!(true)));
    let drag = app.drags().last();
    drag.let_go(LetGo::On(Receiver::finished_only("Kdenlive")));
    let ended = app.drag_ended();
    assert_eq!(
        (ended["finished_only"].clone(), ended["receiver"].clone()),
        (json!(true), json!("Kdenlive")),
        "{ended}"
    );
    assert!(drag.given().is_empty());
    halfway.open();
}

/// An app that waits for a clip still being made gets it once it's made,
/// and the page hears meanwhile that it waits.
#[test]
fn an_app_waiting_for_a_clip_being_made_gets_it_once_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = vodscribe_core::testkit::Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    app.drag_out(&[clip.id]).unwrap();
    let drag = app.drags().last();
    drag.let_go(LetGo::On(Receiver::taking_copies("Finder")));
    eventually("the page hears the app waits", || !app.heard("drag-making").is_empty());
    assert_eq!(app.heard("drag-making")[0]["making"], 1);
    halfway.open();
    assert_eq!(app.drag_ended()["delivered"], true);
    assert_eq!(Media::read(&drag.given()[0]), Some(app.clip_media(&app.made(clip.id))));
}

/// On Linux an MP4 clip let go on DaVinci Resolve is refused it, and the
/// page hears only that (resolve.rs).
#[cfg(target_os = "linux")]
#[test]
fn a_drag_let_go_on_resolve_is_refused_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.drag_out(&[clip.id]).unwrap();
    let drag = app.drags().last();
    drag.let_go(LetGo::On(Receiver::taking_files("resolve")));
    let ended = app.drag_ended();
    assert_eq!((ended["resolve"].clone(), ended["delivered"].clone()), (json!("refused"), json!(false)), "{ended}");
    assert!(drag.given().is_empty());
}

/// A file the app couldn't delete as it ran (a folder it can't write to
/// holds it here, as Windows holds one open) is deleted at the next start,
/// read from the list its library kept (files.rs `Leftovers`).
#[cfg(unix)]
#[test]
fn a_file_left_undeleted_goes_at_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let file = PathBuf::from(clip.file_path.clone().unwrap());
    let (clips, store) = (app.paths().clips(), app.paths().leftovers());
    let mode = |m| std::fs::set_permissions(&clips, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(file.is_file(), "deleted after all");
    let folder = app.quit();
    assert!(
        std::fs::read_to_string(&store).unwrap().contains(&*clip.file_path.unwrap()),
        "not kept for the next start"
    );
    mode(0o755);
    let _app = TestApp::on(folder);
    assert!(!file.exists(), "left after the next start");
    assert!(!store.exists(), "still listed");
}

/// The app's clock stands still till the test moves it, and a cut's
/// progress goes by it: a cut over in no time says nothing of its progress,
/// and one the clock moved on for says how far it was then.
#[test]
fn the_apps_clock_stands_still_till_the_test_moves_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let before = app.clock().now();
    let still = app.make_clip(vod.id, "0:10", "0:20");
    assert_eq!(app.clock().now(), before, "moved by itself");
    let progress = |id: i64| -> Vec<Value> {
        app.heard("clip-progress").into_iter().filter(|p| p["id"] == id).map(|p| p["progress"].clone()).collect()
    };
    assert_eq!(progress(still.id), Vec::<Value>::new());
    let first = vodscribe_core::testkit::Gate::new();
    app.ffmpeg.holds_at(0.25, &first);
    let moved = app.add_clip(vod.id, "0:30", "0:40").unwrap();
    first.reached();
    app.clock().advance(std::time::Duration::from_secs(1));
    assert_eq!(app.clock().now() - before, std::time::Duration::from_secs(1));
    first.open();
    app.made(moved.id);
    assert_eq!(progress(moved.id), [json!(0.25)]);
}

/// A cut held at its end has its file made and the library not yet told:
/// the clip is still being made till the gate opens.
#[test]
fn a_cut_held_at_its_end_is_made_but_not_yet_recorded() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let ended = vodscribe_core::testkit::Gate::new();
    app.holds_cut_ends(&ended);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    ended.reached();
    let files: Vec<PathBuf> = std::fs::read_dir(app.paths().clips()).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(Media::read(&files[0]).is_some(), "not whole");
    assert_eq!(app.clip(clip.id).unwrap().status, ClipStatus::Cutting);
    ended.open();
    let made = app.made(clip.id);
    assert_eq!(made.file_path.map(PathBuf::from), Some(files[0].clone()));
}

/// The variables an app was started with are its test's own: another app
/// running at once, and the process's, aren't seen.
#[test]
fn the_variables_an_app_was_started_with_are_its_tests_own() {
    let (waits, other) = (TestApp::new(), TestApp::new());
    waits.started_with("VODSCRIBE_DRAG_WAITS", "1");
    assert_eq!(crate::system::var(waits.handle(), "VODSCRIBE_DRAG_WAITS").as_deref(), Some("1"));
    assert_eq!(crate::system::var(other.handle(), "VODSCRIBE_DRAG_WAITS"), None);
    assert_eq!(crate::system::var(waits.handle(), "PATH"), None, "the process's");
}

/// The window has a screen only once the test gives it one; then it keeps
/// the frame the player shows (a fake video's, decoded by the fake ffmpeg,
/// saying its number) and black once it's cleared, and once it's closed for
/// good it's shown nothing more.
#[test]
fn the_screen_is_the_tests_and_keeps_what_the_player_shows_till_closed() {
    let app = TestApp::new();
    assert!(!crate::screen::attached(app.handle()), "the mock runtime's window has none");
    app.with_screen();
    assert!(crate::screen::attached(app.handle()));
    let mut source = Media::video(10.0);
    let video = source.video.as_mut().unwrap();
    (video.width, video.height) = (32, 18);
    let vod = app.add_file("Day 3.mp4", &source);
    app.invoke("player_open", json!({ "id": vod.id, "at": 2.0, "play": false })).unwrap();
    assert_eq!(app.screen().frame_shown(), 60, "the frame at 0:02, of 30 a second");
    let shown = app.screen().showing().unwrap();
    assert_eq!((shown.width, shown.height, shown.pts), (32, 18, 2.0));
    crate::screen::show(app.handle(), None);
    assert!(app.screen().showing().is_none(), "black");
    crate::screen::close(app.handle());
    assert!(app.screen().closed());
    let shows = app.screen().shows();
    crate::screen::show(app.handle(), Some(shown));
    assert!(app.screen().showing().is_none() && app.screen().shows() == shows, "nothing once it's closed");
}

/// The lines VOD `id` has once its transcription has settled, as (start, text).
fn transcribed(app: &TestApp, id: i64) -> Vec<(f64, String)> {
    eventually("transcribed", || !crate::vods::busy(app.db().vod(id).unwrap().unwrap().status));
    app.db().lines(id).unwrap().into_iter().map(|l| (l.start, l.text)).collect()
}

/// Each app's worker transcribes what its queue asks, saying the words it
/// heard where the VOD says them: a section downloaded for a stretch of a
/// site's VOD starts where it was cut, so a word at 1:10 is at 1:10, not ten
/// seconds into the section. Two apps at once hear their own words.
#[test]
fn each_apps_worker_says_its_words_where_the_vod_says_them() {
    let (app, other) = (TestApp::new(), TestApp::new());
    app.worker().hears(vodscribe_core::testkit::said(70.0, "Inside the stretch"));
    other.worker().hears(vodscribe_core::testkit::said(70.0, "Another app's words"));
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let file = other.add_video_file("Day 3.mp4", 600.0);
    for (app, id) in [(&app, vod.id), (&other, file.id)] {
        app.invoke("transcribe_stretch", json!({ "vodId": id, "start": 60.0, "end": 120.0 })).unwrap();
    }
    assert_eq!(transcribed(&app, vod.id), [(70.0, "Inside the stretch".to_string())]);
    assert_eq!(transcribed(&other, file.id), [(70.0, "Another app's words".to_string())]);
    assert_eq!(app.db().audio_path(vod.id).unwrap(), None, "the whole VOD downloaded, not a section");
}

/// A VOD saying `lines` lines, one a second, added: its id. An erasure of a
/// thousand takes four parts (a part erases a third of a thousand lines).
fn a_long_transcript(app: &TestApp, lines: usize) -> i64 {
    let vod = app.add_video_file("A long talk.mp4", lines as f64);
    let said: Vec<vodscribe_core::transcript::Segment> = (0..lines)
        .map(|i| {
            let words = vodscribe_core::testkit::said(i as f64, "word");
            vodscribe_core::transcript::Segment { start: i as f64, end: i as f64 + 0.5, text: "word".into(), words }
        })
        .collect();
    app.db().insert_segments(vod.id, &said).unwrap();
    vod.id
}

/// An erasure held between its parts has erased one and let go of the
/// library; held in a part, it keeps the library, while the views' reads,
/// on a connection of their own, answer. Let go, it erases the rest.
#[test]
fn an_erasure_is_held_between_its_parts_or_in_one() {
    let app = TestApp::new();
    let vod = a_long_transcript(&app, 1000);
    let between = Gate::new();
    app.holds_erasures(&between);
    app.invoke("delete_vod", json!({ "id": vod })).unwrap();
    between.reached();
    let left = app.db().erase_left(vod).unwrap();
    assert!(0 < left && left < 1000, "{left} lines left after a part");
    assert!(app.state().db.try_lock().is_ok(), "the library held between parts");
    let in_a_part = Gate::new();
    app.holds_erasure_parts(&in_a_part);
    app.holds_erasures(&Gate::opened());
    between.open();
    in_a_part.reached();
    assert!(app.state().db.try_lock().is_err(), "the library let go of in a part");
    assert_eq!(app.invoke("list_vods", json!({})), Ok(json!([])), "a view's read waited");
    in_a_part.open();
    app.erasures_done();
    assert_eq!(app.db().erase_left(vod).unwrap(), 0);
}

/// An edit's plan held once it's worked out isn't answered till let go;
/// one asked meanwhile, not held, is.
#[test]
fn a_plan_held_is_answered_once_let_go() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.invoke("create_edit", json!({})).unwrap()["id"].as_i64().unwrap();
    app.invoke("add_range_to_edit", json!({ "editId": edit, "vodId": vod.id, "start": 10.0, "end": 20.0 })).unwrap();
    let planned = Gate::new();
    app.holds_plans(&planned);
    let handle = app.handle().clone();
    let first = std::thread::spawn(move || tauri::async_runtime::block_on(crate::player::player_plan(handle, edit)));
    planned.reached();
    app.holds_plans(&Gate::opened());
    let second = app.invoke("player_plan", json!({ "id": edit })).unwrap();
    assert_eq!(second.as_array().map(Vec::len), Some(1), "{second}");
    assert!(!first.is_finished(), "answered while held");
    planned.open();
    assert_eq!(first.join().unwrap().map(|stretches| stretches.len()), Ok(1));
}

/// A search held once it's asked hasn't run: one typed after it runs
/// first, and the one held, typed, gives way to it.
#[test]
fn a_search_held_once_asked_lets_one_typed_after_it_go_first() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.says(vod.id, 10.0, "The Eagle has landed");
    let asked = Gate::new();
    app.holds_searches(&asked);
    let handle = app.handle().clone();
    let search = move |handle| {
        let filter = vodscribe_core::db::SearchFilter::default();
        tauri::async_runtime::block_on(crate::vods::search(handle, "eagle".into(), filter, Some(true), None))
    };
    let first = std::thread::spawn({
        let handle = handle.clone();
        move || search(handle).map(|_| ())
    });
    asked.reached();
    app.holds_searches(&Gate::opened());
    let second = app.invoke("search", json!({ "query": "eagle", "filter": {}, "typed": true })).unwrap();
    assert_eq!(second["hits"].as_array().map(Vec::len), Some(1), "{second}");
    asked.open();
    assert_eq!(first.join().unwrap(), Err("overtaken by a newer search".to_string()));
}

/// A settings file read and found unreadable, held before it's set aside,
/// is left as a save meanwhile wrote it; a save held before its turn lets
/// one asked after it write first, and then writes over it.
#[test]
fn the_settings_are_held_after_a_read_and_before_a_save() {
    use vodscribe_core::settings::{Settings, Theme};
    let app = TestApp::new();
    let path = app.paths().settings();
    std::fs::write(&path, "not settings").unwrap();
    let read = Gate::new();
    app.holds_settings_reads(&read);
    let loading = std::thread::spawn({
        let path = path.clone();
        move || Settings::read(&path).unwrap()
    });
    read.reached();
    let dark = Settings { theme: Theme::Dark, ..Settings::default() };
    dark.save(&path).unwrap();
    read.open();
    assert_eq!(loading.join().unwrap().theme, Theme::Dark, "the settings saved meanwhile not read");
    assert_eq!(Settings::load(&path).theme, Theme::Dark, "the file saved meanwhile set aside");
    assert_eq!(Settings::taken_aside(&path), None);
    let asked = Gate::new();
    app.holds_settings_saves(&asked);
    let saving = std::thread::spawn({
        let path = path.clone();
        move || Settings { theme: Theme::Light, ..Settings::default() }.save(&path).unwrap()
    });
    asked.reached();
    app.holds_settings_saves(&Gate::opened());
    Settings::default().save(&path).unwrap();
    assert_eq!(Settings::load(&path).theme, Theme::System, "the save asked after it went first");
    asked.open();
    saving.join().unwrap();
    assert_eq!(Settings::load(&path).theme, Theme::Light);
}

/// A line said by someone is read with their name, and one said by no one
/// without; a site's VOD added on a channel is that channel's, and the fake
/// site says so again after a restart, when the details are asked anew.
#[test]
fn a_line_has_its_speaker_and_a_vod_its_channel() {
    let app = TestApp::new();
    let vod = app.add_site_vod_of("twitch", "2901646294", "Day 3", 600.0, "Ada Plays");
    assert_eq!(app.db().vod(vod.id).unwrap().unwrap().info.channel.as_deref(), Some("Ada Plays"));
    app.says_as(vod.id, 10.0, "Hello chat", "Ada");
    app.says(vod.id, 20.0, "Said by no one named");
    let lines = app.invoke("transcript", json!({ "vodId": vod.id })).unwrap();
    assert_eq!(lines[0]["speaker"], "Ada");
    assert_eq!(lines[0]["text"], "Hello chat");
    assert!(lines[1].get("speaker").is_none(), "{lines}");
    let app = TestApp::on(app.quit());
    let yt_dlp = vodscribe_core::tools::YtDlp { path: app.yt_dlp.path().into(), js_runtime: None, cache: None };
    let asked = app.paths().root.with_file_name("details.json");
    let no = std::sync::atomic::AtomicBool::new(false);
    let info = vodscribe_core::fetch::probe(&yt_dlp, &vod.info.url, &asked, &no).unwrap();
    assert_eq!(info.channel.as_deref(), Some("Ada Plays"));
}

/// A clip dragged out to an editor through the kit hands it the clip's
/// file, and the erasures are done once none is listed with the jobs.
#[test]
fn a_clip_dragged_out_gives_its_file_and_erasures_are_waited_out() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let given = app.dragged_out(&clip);
    assert_eq!(Media::read(&given), Some(app.clip_media(&clip)));
    let other = a_long_transcript(&app, 1000);
    let between = Gate::new();
    app.holds_erasures(&between);
    app.invoke("delete_vod", json!({ "id": other })).unwrap();
    between.reached();
    let jobs = app.invoke("list_jobs", json!({})).unwrap();
    assert!(jobs.as_array().unwrap().iter().any(|job| job["kind"] == "erase"), "{jobs}");
    between.open();
    app.erasures_done();
    assert_eq!(app.db().erase_left(other).unwrap(), 0);
}

/// A library whose worker was faked has it again from its next start, so
/// a transcription its queue takes up again reaches a worker (which hears
/// nothing till told) and is done, rather than failing for want of one.
#[test]
fn a_restarted_app_has_its_worker_from_the_start() {
    let app = TestApp::new();
    let held = Gate::new();
    app.worker().hears(vodscribe_core::testkit::said(10.0, "Before the quit"));
    app.worker().holds(&held);
    let vod = app.add_video_file("Day 3.mp4", 300.0);
    app.invoke("transcribe_stretch", json!({ "vodId": vod.id, "start": 0.0, "end": null })).unwrap();
    held.reached();
    eventually("its first minute written", || app.db().requests(vod.id).unwrap().iter().any(|s| s.reached.is_some()));
    let app = TestApp::on(app.quit());
    transcribed(&app, vod.id);
    let done = app.db().vod(vod.id).unwrap().unwrap();
    assert_eq!((done.status, done.error), (vodscribe_core::db::Status::Done, None), "no worker took it up");
}

/// A thread a command started and didn't wait for (`started`: an added
/// file's picture asked for, vods.rs `announce_file`) still running as the
/// app ends is waited for before the app's state goes: let go only once the
/// end has begun, it still finds the state. (Ended under it, a real one read
/// freed memory.)
#[test]
fn the_apps_end_waits_for_the_threads_its_commands_started() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let app = TestApp::new();
    let late = Gate::new();
    let found = Arc::new(AtomicBool::new(false));
    let handle = app.handle().clone();
    let thread = std::thread::spawn({
        let (late, found, handle) = (late.clone(), found.clone(), handle.clone());
        move || {
            late.wait();
            found.store(handle.try_state::<AppState>().is_some(), Ordering::SeqCst);
        }
    });
    started(app.handle(), thread);
    late.reached();
    assert_eq!(app.threads_running(), 1);
    // Let go once the app's end waits for it, or (were it not to) its state is gone.
    let opener = std::thread::spawn(move || {
        let waited_for = || handle.try_state::<Started>().is_none_or(|s| s.lock().is_empty());
        while handle.try_state::<AppState>().is_some() && !waited_for() {
            std::thread::yield_now();
        }
        late.open();
    });
    drop(app);
    opener.join().unwrap();
    assert!(found.load(Ordering::SeqCst), "the app's state went before the thread it started ended");
}

/// The thread an added file's command starts to ask for its picture
/// (vods.rs `announce_file`) is one the app waits for (`threads_done`).
#[test]
fn an_added_files_picture_is_asked_for_on_a_thread_the_app_waits_for() {
    let app = TestApp::new();
    let path = app.paths().root.with_file_name("files").join("Day 4.mp4");
    Media::video(60.0).write(&path);
    app.run(crate::vods::add_files(app.handle().clone(), vec![path.to_string_lossy().into_owned()], None)).unwrap();
    let started = app.app.state::<Started>().lock().len();
    assert_eq!(started, 1, "its thread isn't waited for");
    app.threads_done();
    assert_eq!(app.threads_running(), 0);
}

/// An app starts on a library that won't open, as the app's own start
/// does (lib.rs `open_at_start`): on the recovery screen, with the error
/// the page shows, and none of the rest; and it ends.
#[test]
fn an_app_starts_on_a_library_that_wont_open_on_the_recovery_screen() {
    let folder = Folder::new();
    let paths = folder.paths();
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a library").unwrap();
    let app = TestApp::on(folder);
    let problem = app.invoke("library_problem", json!({})).unwrap();
    assert!(problem["error"].as_str().is_some_and(|p| p.contains("open the library")), "{problem}");
    assert_eq!(problem["wrong"], json!("library"));
    assert!(app.handle().try_state::<AppState>().is_none(), "the rest started");
}

/// The fakes told what to do as an app starts are told before its queues
/// take up what was left: a cut left unmade, held as it begins again, is
/// held from its first run.
#[test]
fn fakes_told_as_an_app_starts_are_told_before_its_queues_run() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let first = Gate::new();
    app.ffmpeg.holds_at(0.25, &first);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    first.reached();
    let again = Gate::new();
    let app = TestApp::on_with(app.kill(), |fakes| fakes.ffmpeg.holds_at(0.25, &again));
    again.reached();
    assert_ne!(app.clip(clip.id).unwrap().status, ClipStatus::Ready, "made before it was let go");
    again.open();
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
}

/// A quit stops what its app started (lib.rs `quit`, `tools::stop_tracked`),
/// and only that: another test's app, its cut held as this one's is, makes
/// its clip once let go.
#[test]
fn a_quit_stops_only_what_its_own_app_started() {
    let (ours, theirs) = (TestApp::new(), TestApp::new());
    let (held, theirs_held) = (Gate::new(), Gate::new());
    ours.ffmpeg.holds_at(0.5, &held);
    theirs.ffmpeg.holds_at(0.5, &theirs_held);
    let vod = ours.add_video_file("Day 3.mp4", 60.0);
    ours.add_clip(vod.id, "0:10", "0:20").unwrap();
    let their_vod = theirs.add_video_file("Day 3.mp4", 60.0);
    let their_clip = theirs.add_clip(their_vod.id, "0:10", "0:20").unwrap();
    held.reached();
    theirs_held.reached();
    let _folder = ours.quit();
    theirs_held.open();
    assert_eq!(theirs.made(their_clip.id).status, ClipStatus::Ready, "the other app's cut was stopped");
}

/// A quit with a transcription's download under way ends at once, as the
/// app's process does (lib.rs `quit`: "The library's writes stop first, so
/// the jobs whose processes stop don't record that as a failure"): what the
/// download writes as it stops is refused, not waited for (5 seconds each),
/// and the next start carries it on.
#[test]
fn a_quit_with_a_transcriptions_download_held_ends_at_once() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let asked = json!({ "vodId": vod.id, "start": 60.0, "end": 120.0 });
    app.invoke("transcribe_stretch", asked).unwrap();
    begun.reached();
    let quitting = std::time::Instant::now();
    let folder = app.quit();
    let took = quitting.elapsed();
    assert!(took < std::time::Duration::from_secs(4), "the quit waited for a write: {took:?}");
    let again = Gate::new();
    let _app = TestApp::on_with(folder, |fakes| fakes.yt_dlp.holds(&again));
    again.reached();
}

/// An app ends itself as its event loop's end would end it (lib.rs `exit`,
/// which Tauri's mock runtime can't): quit's work done, the code it ended
/// with kept, and its folder the test's to start it on again.
#[test]
fn an_app_ends_itself_as_its_event_loop_would() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": clip.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    app.invoke("cut_clips", json!({ "ids": [clip.id] })).unwrap();
    crate::exit(app.handle(), 3);
    let (code, folder) = app.exited();
    assert_eq!(code, 3);
    let app = TestApp::on(folder);
    assert!(app.clip(clip.id).is_none(), "quit's work wasn't done: the cut clip is still there");
}

/// The app's network is the fake's: every site's and service's host is
/// (`Net::sites`), so a request nothing answers gets 404 and none reaches a
/// real site; a name a test gives is checked as it says.
#[test]
fn the_apps_network_reaches_no_real_site() {
    let app = TestApp::new();
    let never = std::sync::atomic::AtomicBool::new(false);
    for url in ["https://www.twitch.tv/videos/1", "https://dl.vodscribe.com/streamers.json", "https://7tv.io/v3/x"] {
        let err = vodscribe_core::net::get_bytes(url, 100, &never).unwrap_err();
        assert!(vodscribe_core::net::is_client_error(&err), "{url}: {err:#}");
    }
    app.net.local("kit-nas.example");
    assert!(app.invoke("add_vod", json!({ "url": "https://kit-nas.example/v/1" })).is_err());
}

/// The chat queue runs once a test asks (`fetches_chats`), as the app's
/// start runs it, and ends with its test, a fetch held at a gate the test
/// never opened included.
#[test]
fn the_chat_queue_runs_once_asked_and_ends_with_its_test() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0);
    app.yt_dlp.serves_chat(&vod.info.url, vec![yt_dlp::chat_line(10.0, "@ada", "hi")]);
    let gate = Gate::new();
    app.yt_dlp.holds_chat(&gate);
    app.fetches_chats();
    gate.reached();
    drop(app);
}

/// A file with no path dropped on the window is received as the system's
/// drop target hands it over: heard by name as it comes over, listed with
/// the jobs while its bytes come, then added as a VOD, which the page opens.
/// One its app fails to give, and one let go of, leave nothing; a drag of
/// none the window takes is refused as it comes over.
#[test]
fn a_drop_of_files_with_no_path_is_received_as_the_test_gives_them() {
    let app = TestApp::new();
    let media = Media::video(60.0).to_bytes();
    let mut given = app.drop_files(&[("Day 3.mp4", Some(media.len() as u64)), ("notes.txt", None)]);
    assert_eq!(given.len(), 1, "the text file isn't taken");
    let entered = app.heard("tauri://drag-enter");
    assert_eq!(entered.last().unwrap()["paths"], json!(["Day 3.mp4"]));
    assert_eq!(app.heard("tauri://drag-drop").last().unwrap()["paths"], json!([]));
    let mut day3 = given.remove(0);
    day3.give(&media[..10]).unwrap();
    let jobs = app.invoke("list_jobs", json!({})).unwrap();
    assert_eq!((jobs[0]["kind"].clone(), jobs[0]["label"].clone()), (json!("receive"), json!("Day 3.mp4")));
    day3.give(&media[10..]).unwrap();
    day3.whole();
    app.threads_done();
    let opened = app.heard("received").last().cloned().unwrap();
    assert_eq!(opened["kind"], "open");
    let vod = app.db().vod(opened["vod"].as_i64().unwrap()).unwrap().unwrap();
    assert_eq!(Media::read(Path::new(vod.source_path.as_deref().unwrap())).map(|m| m.duration), Some(60.0));
    // Failed by its app, and let go of: nothing left of either.
    let mut failed = app.drop_files(&[("Day 4.mp4", None)]).remove(0);
    failed.give(b"FAKE").unwrap();
    failed.fails("the archive is broken");
    drop(app.drop_files(&[("Day 5.mp4", None)]));
    let failures: Vec<_> = app.heard("received").into_iter().filter(|r| r["kind"] == "failed").collect();
    assert_eq!(failures.len(), 1, "a let-go is no failure: {failures:?}");
    assert_eq!(failures[0]["name"], "Day 4.mp4");
    let incoming = std::fs::read_dir(app.paths().received_incoming()).unwrap().count();
    // The app's note there alone (`Paths::received_incoming_note`).
    assert_eq!(incoming, 1, "something left being received");
    assert_eq!(app.invoke("list_jobs", json!({})), Ok(json!([])));
    // None the window takes: refused as it comes over.
    let heard = app.heard("tauri://drag-enter").len();
    assert!(app.drop_files(&[("notes.txt", None)]).is_empty());
    assert_eq!(app.heard("tauri://drag-enter").len(), heard);
}

/// On Linux, a drop whose app saved nothing for the window (an archive
/// manager that couldn't) is told to the page as a file not handed over.
#[cfg(target_os = "linux")]
#[test]
fn a_drop_given_nothing_is_told_to_the_page() {
    let app = TestApp::new();
    app.drop_gives_nothing("the archive manager couldn't save");
    let told = app.heard("received");
    assert_eq!(told, [json!({ "kind": "failed", "name": null, "why": "The app it came from didn't hand it over." })]);
}

/// Files with paths, and links from a browser, dropped on the window reach
/// the page as Tauri's own drag-drop events, as paths.
#[test]
fn a_drop_of_paths_or_links_reaches_the_page_as_paths() {
    let app = TestApp::new();
    let file = app.paths().root.with_file_name("files").join("Day 3.mp4");
    app.drop_paths(std::slice::from_ref(&file));
    assert_eq!(app.heard("tauri://drag-drop").last().unwrap()["paths"], json!([file]));
    app.drop_links(&["https://www.twitch.tv/videos/2901646294"]);
    let dropped = app.heard("tauri://drag-drop");
    assert_eq!(dropped.last().unwrap()["paths"], json!(["https://www.twitch.tv/videos/2901646294"]));
    assert_eq!(app.heard("tauri://drag-enter").len(), 2);
}

/// A test's app finds no program of this computer's on the PATH, so it
/// lacks yt-dlp once its own is gone, and has a graphics card only where
/// the test gives it one (`gpu_status`).
#[test]
fn an_app_finds_only_the_programs_its_test_gives_it() {
    let app = TestApp::new();
    assert_eq!(app.invoke("gpu_status", json!({})).unwrap()["gpu"], json!(null));
    assert!(vodscribe_core::tools::find_yt_dlp(&app.paths().bin()).is_some());
    app.lacks_yt_dlp();
    assert!(vodscribe_core::tools::find_yt_dlp(&app.paths().bin()).is_none(), "the computer's yt-dlp found");
    assert_eq!(app.invoke("setup_status", json!({})).unwrap()["yt_dlp"], json!(false));
    app.nvidia_smi().shows("NVIDIA GeForce RTX 4070", 12282, 11000);
    let gpu = app.invoke("gpu_status", json!({})).unwrap()["gpu"].clone();
    assert_eq!(gpu, json!({ "name": "NVIDIA GeForce RTX 4070", "total_mb": 12282, "free_mb": 11000 }));
}

/// yt-dlp goes (`TestApp::lacks_yt_dlp`) only between the queue's looks for
/// its next request, never in the middle of one: a look that had found it
/// there would take a link asked for after it went, and fail it, where the
/// app has it wait (worker.rs `next_job`). A command held with the queue
/// locked stands for the look.
#[test]
fn yt_dlp_goes_only_between_the_queues_looks() {
    let app = TestApp::new();
    let look = Gate::new();
    app.state().worker.holds_next_control(&look);
    let handle = app.handle().clone();
    let looking = std::thread::spawn(move || {
        handle.state::<AppState>().worker.control(0, crate::worker::Stop::Pause, || Ok(())).unwrap()
    });
    look.reached();
    let yt_dlp = app.yt_dlp.path().to_path_buf();
    // A moment for it to go in, if it didn't wait.
    let there = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let there = yt_dlp.is_file();
        look.open();
        there
    });
    app.lacks_yt_dlp();
    assert!(there.join().unwrap(), "gone in the middle of a look");
    looking.join().unwrap();
    assert!(!app.yt_dlp.path().is_file());
}

/// The app's quit stops the GPU add-on's download as the process's end
/// stops the real one's, its thread ended once `quit` returns and the
/// library's writes stopped first (`stop_tracked`): what it had stays, as
/// after a real quit, and it's still asked for (setup.rs `settle_addon`).
/// The fake pack is the test's, at the app's folder (`TestApp::addon`).
#[test]
fn the_apps_quit_stops_the_addons_download_as_the_process_end_does() {
    let app = TestApp::new();
    let addon = app.addon();
    addon.served_by(&app.net);
    let gate = Gate::new();
    app.net.holds_partway(&addon.files()[0].0, 700, &gate);
    app.invoke("install_gpu_pack", json!({})).unwrap();
    gate.reached();
    // What came before the gate written (`gpu_status`'s progress, sent once
    // it is), after the model, which is here and counts as done.
    let model = vodscribe_core::model::GPU_MODEL.total_bytes();
    let had = || app.invoke("gpu_status", json!({})).unwrap()["progress"]["done"].as_u64();
    vodscribe_core::testkit::eventually("700 bytes in", || had() == Some(model + 700));
    let pack = app.paths().gpu_pack();
    let folder = app.quit();
    let part = vodscribe_core::net::part_of(&vodscribe_core::gpu::staging_dir(&pack).join("part-1.download"));
    assert_eq!(std::fs::metadata(&part).map(|m| m.len()).ok(), Some(700), "what it had went");
    let db = vodscribe_core::db::Db::open_in(&folder.paths()).unwrap();
    assert!(db.is_asked(vodscribe_core::asked::Queue::Addon, 0).unwrap(), "no longer asked for");
}
