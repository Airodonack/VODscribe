//! A setting changed in Settings, and the queues that read it: each job
//! takes the settings as they are when its turn comes, so one waiting
//! follows the change and one under way keeps what it began with.
//!
//! Said elsewhere, so not again here: a clip being made as the format
//! changes keeps its own, and a clip made is made again on its next drag
//! (clips/tests/encoding.rs); a kept video waiting keeps the quality it was
//! asked in (videos/tests.rs); a VOD added, refreshed or checked with asking
//! already off, or a library check as it's turned off
//! (annotations/tests.rs).

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use vodscribe_core::settings::{ClipCodec, ClipEncoding, ClipQuality, Settings};
use vodscribe_core::stretches::Transcribed;
use vodscribe_core::testkit::{Gate, Media, Reply, eventually, yt_dlp};

use crate::testkit::TestApp;

/// The settings with `change`'s fields changed, saved as the page saves
/// them (`set_settings`, of all of them).
fn change(app: &TestApp, change: Value) {
    let mut settings = app.invoke("get_settings", json!({})).unwrap();
    for (key, value) in change.as_object().unwrap() {
        settings[key] = value.clone();
    }
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
}

/// Clips made as MOV ProRes at High quality from now.
fn made_as_prores(app: &TestApp) {
    change(app, json!({ "clip_format": "mov", "clip_codec": "prores", "clip_quality": "high" }));
}

const PRORES: ClipEncoding = ClipEncoding { codec: ClipCodec::Prores, quality: ClipQuality::High };

/// A file on this computer, a minute long, whose clip is being made, held
/// halfway at the gate; the clips asked after it are made with no hold.
fn a_clip_being_made(app: &TestApp) -> (i64, i64, Gate) {
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod, "0:01", "0:02").unwrap().id;
    halfway.reached();
    app.ffmpeg.works();
    (vod, clip, halfway)
}

/// A clip waiting its turn as Settings › Encoding changes is made as chosen
/// then; the one being made keeps its own (core settings.rs `ClipEncoding`:
/// "What clips and rendered edits are encoded as"; clips.rs
/// `encoding_to_make`, asked as each make begins).
#[test]
fn a_clip_waiting_its_turn_is_made_as_settings_say_when_it_comes() {
    let app = TestApp::new();
    let (vod, being_made, halfway) = a_clip_being_made(&app);
    let waiting = app.add_clip(vod, "0:10", "0:20").unwrap().id;
    made_as_prores(&app);
    halfway.open();
    assert_eq!(app.made(being_made).encoding, Some(Settings::default().clip_encoding()), "the one being made");
    let made = app.made(waiting);
    assert_eq!(made.encoding, Some(PRORES), "recorded");
    let media = app.clip_media(&made);
    assert_eq!((media.container.as_str(), media.video.unwrap().codec.as_str()), ("mov", "prores"), "its file");
}

/// The same for an edit's: a clip on its clip bar and its render, both
/// waiting as Settings › Encoding changes, are made as chosen then
/// (CHANGELOG.md, 0.7.2: "Clips come in more formats." ("for clips and edits
/// alike")), so the edit isn't one changed since it was rendered.
#[test]
fn an_edits_clip_and_render_waiting_are_made_as_settings_say_when_their_turn_comes() {
    let app = TestApp::new();
    let (vod, _, halfway) = a_clip_being_made(&app);
    let edit = app.edit_of(&[(vod, 0.0, 30.0)]);
    let on_its_bar = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 5.0, "to": 9.0 })).unwrap();
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    made_as_prores(&app);
    halfway.open();
    assert_eq!(app.made(on_its_bar["id"].as_i64().unwrap()).encoding, Some(PRORES), "the clip on its bar");
    let listed = || {
        let edits = app.invoke("list_edits", json!({})).unwrap();
        edits.as_array().unwrap().iter().find(|e| e["id"] == edit).cloned().expect("the edit")
    };
    eventually("the edit rendered", || {
        let (running, waiting) = app.state().clips.listed();
        running != Some(edit) && !waiting.contains(&edit) && listed()["status"] != "cutting"
    });
    let rendered = listed();
    assert_eq!(rendered["status"], "ready", "{}", rendered["error"]);
    assert_eq!(serde_json::from_value::<ClipEncoding>(rendered["encoding"].clone()).unwrap(), PRORES);
    assert_eq!(rendered["current"], true, "said to have changed since");
}

/// How tall the picture in VOD `id`'s kept video is.
fn kept_height(app: &TestApp, id: i64) -> u32 {
    eventually("its video kept", || app.db().vod(id).unwrap().unwrap().media);
    let file = app.db().media_path(id).unwrap().expect("its video recorded");
    Media::read(Path::new(&file)).expect("its video").video.expect("a picture").height
}

/// How tall the picture in clip `id`'s file is, once it's made.
fn clip_height(app: &TestApp, id: i64) -> u32 {
    app.clip_media(&app.made(id)).video.expect("a picture").height
}

/// The quality Settings › Storage chooses is the tallest of every video
/// downloaded from then on, whatever asks for it: a clip's footage, one
/// waiting its turn too, "Keep video", and a transcription of all of a VOD
/// from a site without its own player, which keeps its video (core
/// settings.rs `video_height`: "The tallest video downloaded: kept from
/// other sites … and for clips"; worker.rs `download`: "as tall as the
/// settings allow"). What was downloading keeps the one it began with.
#[test]
fn the_video_quality_chosen_is_the_one_every_download_after_it_takes() {
    let app = TestApp::new();
    app.worker();
    let site_vod = |platform: &str, id: &str| app.add_site_vod(platform, id, "A talk", 60.0).id;
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    let before = app.add_clip(site_vod("twitch", "2901646201"), "0:10", "0:20").unwrap().id;
    downloading.reached();
    app.yt_dlp.holds(&Gate::opened());
    let waiting = app.add_clip(site_vod("twitch", "2901646202"), "0:10", "0:20").unwrap().id;
    change(&app, json!({ "video_height": 480 }));
    downloading.open();
    assert_eq!(clip_height(&app, before), 1080, "the clip whose footage was downloading");
    assert_eq!(clip_height(&app, waiting), 480, "the clip waiting its turn");

    let kept = site_vod("rumble", "v1kept");
    app.invoke("keep_video", json!({ "id": kept })).unwrap();
    assert_eq!(kept_height(&app, kept), 480, "Keep video");

    let transcribed = site_vod("rumble", "v2whole");
    app.invoke("transcribe_stretch", json!({ "vodId": transcribed, "start": 0.0, "end": null })).unwrap();
    assert_eq!(kept_height(&app, transcribed), 480, "a transcription's download");
}

/// The device chosen in Settings › Transcription "takes effect from the next
/// VOD; one already transcribing keeps its device" (setup.rs
/// `set_settings`): the next is planned with the graphics card, and says why
/// the processor did it all the same (worker.rs `plan_transcription`).
#[test]
fn a_device_chosen_while_a_vod_transcribes_is_the_next_vods() {
    let app = TestApp::new();
    change(&app, json!({ "device": "cpu" }));
    let first = app.add_video_file("Day 3.mp4", 120.0).id;
    let next = app.add_video_file("Day 4.mp4", 120.0).id;
    let transcribe = |vod: i64| {
        app.invoke("transcribe_stretch", json!({ "vodId": vod, "start": 0.0, "end": null })).unwrap();
    };
    let partway = Gate::new();
    app.worker().holds(&partway);
    transcribe(first);
    partway.reached();
    transcribe(next);
    change(&app, json!({ "device": "gpu" }));
    app.worker().works();
    partway.open();
    let note = |vod: i64| {
        eventually("it's transcribed", || app.db().vod(vod).unwrap().unwrap().transcribed == Transcribed::All);
        app.db().vod(vod).unwrap().unwrap().note
    };
    assert_eq!(note(first), None, "the one already transcribing");
    assert_eq!(note(next).as_deref(), Some("Transcribed with the processor: the GPU add-on isn't installed."));
}

const FILE_HOST: &str = "https://dl.vodscribe.com";

/// What the file host is asked about YouTube VODs `ids`, by link; it has
/// nothing of them. Only this test's: the tests run at once and share the
/// host, and a request goes to the first that answers it (`Net::replies`).
fn asked_of_the_file_host(app: &TestApp, ids: &'static [&'static str]) -> Arc<Mutex<Vec<String>>> {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = asked.clone();
    app.net.replies(FILE_HOST, move |request| {
        if !ids.iter().any(|id| request.url == vodscription_link(id)) {
            return None;
        }
        kept.lock().unwrap().push(request.url.clone());
        Some(Reply::status(404))
    });
    asked
}

/// The file host's link for YouTube VOD `id`'s VODscription.
fn vodscription_link(id: &str) -> String {
    format!("{FILE_HOST}/annotations/youtube/{id}.json")
}

/// A YouTube VOD `id` the site serves: its link.
fn a_stream(app: &TestApp, id: &str) -> String {
    let link = format!("https://www.youtube.com/watch?v={id}");
    app.yt_dlp.serves(yt_dlp::details("youtube", id, &link, "A stream", 600.0));
    link
}

/// The library has every VOD before the `n`th, of a site the file host never
/// holds. An ask is one at a time for a VOD's id, for the whole process
/// (annotations.rs `ASKING`), so each spec's VODs have ids of their own.
fn numbered(app: &TestApp, n: i64) {
    let next = app.db().vods().unwrap().len() as i64 + 1;
    for i in next..n {
        app.add_site_vod("example", &format!("before-{i}"), "Before", 60.0);
    }
}

/// Asking turned off while a VOD's details are still looked up, the file
/// host isn't asked about it once it's added; turned on, it's asked about
/// the next at once (core settings.rs `ask_for_annotations`: "off, nothing
/// is asked"; CHANGELOG.md, 0.7.0: "Asking for annotations can be off.").
#[test]
fn asking_turned_off_while_a_vod_is_added_asks_nothing_about_it() {
    let app = TestApp::new();
    numbered(&app, 61);
    let asked = asked_of_the_file_host(&app, &["turnoff0061", "turnson0062"]);
    let link = a_stream(&app, "turnoff0061");
    let looking = Gate::new();
    app.yt_dlp.holds_details(&looking);
    let handle = app.handle().clone();
    let adding =
        std::thread::spawn(move || tauri::async_runtime::block_on(crate::vods::add_vod(handle, link, None)).map(drop));
    looking.reached();
    change(&app, json!({ "ask_for_annotations": false }));
    looking.open();
    adding.join().unwrap().expect("added");
    app.threads_done();
    assert_eq!(*asked.lock().unwrap(), Vec::<String>::new(), "asked though it's off");

    change(&app, json!({ "ask_for_annotations": true }));
    let link = a_stream(&app, "turnson0062");
    app.invoke("add_vod", json!({ "url": link })).unwrap();
    app.threads_done();
    assert_eq!(*asked.lock().unwrap(), [vodscription_link("turnson0062")]);
}

/// The same as a VOD's details are refreshed (its row's "Refresh details",
/// which asks again as when it was added: vods.rs `refresh_details`).
#[test]
fn asking_turned_off_while_a_vod_is_refreshed_asks_nothing_about_it() {
    let app = TestApp::new();
    numbered(&app, 63);
    let vod = app.add_site_vod("youtube", "refresh0063", "A stream", 600.0).id;
    let asked = asked_of_the_file_host(&app, &["refresh0063"]);
    let looking = Gate::new();
    app.yt_dlp.holds_details(&looking);
    let handle = app.handle().clone();
    let refreshing = std::thread::spawn(move || {
        tauri::async_runtime::block_on(crate::vods::refresh_details(handle, vod)).map(|vod| vod.is_some())
    });
    looking.reached();
    change(&app, json!({ "ask_for_annotations": false }));
    looking.open();
    assert!(refreshing.join().unwrap().unwrap(), "refreshed");
    app.threads_done();
    assert_eq!(*asked.lock().unwrap(), Vec::<String>::new(), "asked though it's off");

    change(&app, json!({ "ask_for_annotations": true }));
    app.invoke("refresh_details", json!({ "vodId": vod })).unwrap();
    app.threads_done();
    assert_eq!(*asked.lock().unwrap(), [vodscription_link("refresh0063")]);
}

/// Reset settings puts "every setting in Settings back as it started"
/// (CHANGELOG.md, 0.4.1), for the queues too: the next clip, its footage and
/// the next VOD's look-up are as on a new library.
#[test]
fn after_reset_settings_the_next_jobs_are_as_on_a_new_library() {
    let app = TestApp::new();
    numbered(&app, 64);
    let asked = asked_of_the_file_host(&app, &["isreset0064"]);
    made_as_prores(&app);
    change(&app, json!({ "video_height": 480, "ask_for_annotations": false }));
    app.invoke("reset_settings", json!({})).unwrap();

    let link = a_stream(&app, "isreset0064");
    let vod = app.invoke("add_vod", json!({ "url": link })).unwrap()["vod"]["id"].as_i64().unwrap();
    app.threads_done();
    assert_eq!(*asked.lock().unwrap(), [vodscription_link("isreset0064")]);
    let clip = app.make_clip(vod, "0:10", "0:20");
    assert_eq!(clip.encoding, Some(Settings::default().clip_encoding()));
    assert_eq!(clip_height(&app, clip.id), 1080);
}
