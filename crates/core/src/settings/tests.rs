//! The specs of the settings file, at its seam: `Settings::read`, `Settings::load`
//! and `Settings::save` on a file in a folder of its own, and the JSON as written.
//! A spec each, named as it is said.

use super::*;
use serde_json::{Value, json};

/// A settings folder of its own, and the file as the app reads it.
struct File {
    dir: crate::TempDir,
    path: PathBuf,
}

impl File {
    /// A folder with no settings file in it.
    fn none(name: &str) -> Self {
        let dir = crate::TempDir::new(name);
        let path = dir.join("settings.json");
        File { dir, path }
    }

    /// A folder with a settings file written as `text`, by hand or by an
    /// older version.
    fn with(name: &str, text: &str) -> Self {
        let file = Self::none(name);
        fs::write(&file.path, text).unwrap();
        file
    }

    fn load(&self) -> Settings {
        Settings::load(&self.path)
    }

    /// The file as the page reads it.
    fn written(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.path).unwrap()).unwrap()
    }

    /// Saved as it is, then read again as the next launch does.
    fn saved_and_loaded(&self, settings: &Settings) -> Settings {
        settings.save(&self.path).unwrap();
        self.load()
    }
}

/// The settings a file written as `json` is read as.
fn read(json: &str) -> Settings {
    File::with("settings-read", json).load()
}

/// Read, saved and read again: what the user gets at the launch after the one
/// that changed `change`.
fn left_as(json: &str, change: impl FnOnce(&mut Settings)) -> Settings {
    let file = File::with("settings-left", json);
    let mut settings = file.load();
    change(&mut settings);
    file.saved_and_loaded(&settings)
}

/// Missing settings are the defaults (settings.rs `read`: "Missing settings
/// are the defaults").
#[test]
fn no_settings_file_is_every_default() {
    let file = File::none("settings-missing");
    let loaded = file.load();
    assert_eq!(loaded.theme, Theme::System);
    assert_eq!(loaded.video_height, None);
    assert_eq!(loaded.clip_encoding(), ClipEncoding::default());
    assert!(loaded.ask_for_annotations && loaded.load_cast_pictures && !loaded.show_keys);
    assert!(loaded.key_bindings.is_empty());
    assert_eq!(loaded.emote_providers.enabled(), Vec::<&str>::new());
    assert!(!file.path.exists(), "reading writes nothing");
}

/// Unreadable settings are the defaults (settings.rs `read`: "A file that
/// isn't a JSON object ... is read as the defaults too"). What becomes of the
/// file is `an_unreadable_settings_file_is_set_aside_not_saved_over`; a value
/// that can't be read in a file that can is
/// `a_value_a_newer_version_wrote_loses_only_itself`.
#[test]
fn an_unreadable_settings_file_is_every_default() {
    for text in ["", "{", "not settings", r#"["theme"]"#, "null", r#""dark""#] {
        let loaded = read(text);
        assert_eq!(loaded.theme, Theme::System, "{text:?}");
        assert_eq!(loaded.video_height, None, "{text:?}");
        assert!(loaded.ask_for_annotations, "{text:?}");
    }
}

/// A key binding written by hand in the wrong shape (a string for a
/// list, a number in one) made the whole file unreadable, so every
/// setting fell back to its default, and the next change saved those
/// over the file. Only the bindings that aren't lists of keys go
/// (settings.rs `bindings`: "any other (the file edited by hand, or a later
/// version's shape) is left out, so that action has its defaults, rather
/// than every binding going with it").
#[test]
fn a_misshapen_key_binding_loses_only_itself() {
    let loaded = read(
        r#"{"theme": "dark", "video_height": 720, "key_bindings":
            {"undo": "Ctrl+q", "redo": ["Ctrl+y", 5], "mute.toggle": [], "play.toggle": ["p", "k"], "x": null}}"#,
    );
    assert_eq!((loaded.theme, loaded.video_height), (Theme::Dark, Some(720)));
    assert_eq!(loaded.key_bindings.keys().collect::<Vec<_>>(), ["mute.toggle", "play.toggle"]);
    assert_eq!(loaded.key_bindings["play.toggle"], ["p", "k"]);
    let loaded = read(r#"{"theme": "light", "key_bindings": ["undo"]}"#);
    assert_eq!(loaded.theme, Theme::Light);
    assert!(loaded.key_bindings.is_empty());
}

/// "Every keyboard control can be changed" (CHANGELOG.md, 0.6.0); a file
/// from before has none (settings.rs `key_bindings`: "The keyboard controls
/// the user changed"), as does a new one.
#[test]
fn key_bindings_start_empty() {
    // A settings.json as 0.5.x wrote it: no key bindings.
    let old = read(r#"{"device": "cpu", "theme": "dark", "emote_providers": [], "video_height": 720}"#);
    assert!(old.key_bindings.is_empty());
    assert!(File::none("settings-new").load().key_bindings.is_empty());
    assert_eq!(File::none("settings-new-saved").saved_and_loaded(&Settings::default()).key_bindings.len(), 0);
}

/// A binding of no keys is kept as none, not put back to its default
/// (settings.rs `key_bindings`: "an empty one for none").
#[test]
fn a_key_binding_of_no_keys_is_kept_as_none() {
    let again = left_as(r#"{"key_bindings": {"play.toggle": ["p"], "mute.toggle": []}}"#, |_| {});
    assert!(again.key_bindings["mute.toggle"].is_empty());
    assert_eq!(again.key_bindings["play.toggle"], ["p"]);
}

/// Bindings of actions the page no longer has stay in the file as they are
/// (settings.rs `key_bindings`: "ids it no longer has are kept as they are").
#[test]
fn bindings_of_actions_the_page_no_longer_has_are_kept() {
    let file = File::with("settings-gone", r#"{"key_bindings": {"gone.away": ["x", "Ctrl+x"]}}"#);
    file.saved_and_loaded(&file.load());
    assert_eq!(file.written()["key_bindings"], json!({"gone.away": ["x", "Ctrl+x"]}));
}

/// All off until the user turns them on (settings.rs `emote_providers`: "All
/// off until the user turns them on, since each is a service contacted";
/// CHANGELOG.md, 0.2.1, "Chat can show 7TV, BetterTTV and FrankerFaceZ
/// emotes": "Each is off until you turn it on").
#[test]
fn emote_providers_start_off() {
    for loaded in [File::none("settings-emotes").load(), read("{}"), read(r#"{"emote_providers": []}"#)] {
        assert_eq!(loaded.emote_providers.enabled(), Vec::<&str>::new());
        assert_eq!(loaded.emote_providers.0.len(), crate::word_emotes::PROVIDER_IDS.len());
        assert!(loaded.emote_providers.0.iter().all(|p| !p.on));
    }
}

/// The known providers, the first of each, in the order the user gave (the
/// order that wins), any missing added after, off (settings.rs
/// `EmoteProviders::from`: "Keeps the known ids, first of each, in the order
/// given; any missing are added after, off"; CHANGELOG.md, 0.2.1, same
/// bullet: "drag them to choose which wins").
#[test]
fn emote_providers_keep_their_order_and_only_known_ones_once_with_new_ones_after_off() {
    let saved = left_as(
        r#"{"emote_providers": [{"id": "ffz", "on": true}, {"id": "nope", "on": true}, {"id": "ffz", "on": false}, {"id": "7tv", "on": true}]}"#,
        |_| {},
    );
    assert_eq!(saved.emote_providers.enabled(), ["ffz", "7tv"]);
    let order: Vec<_> = saved.emote_providers.0.iter().map(|p| (p.id.as_str(), p.on)).collect();
    assert_eq!(order, [("ffz", true), ("7tv", true), ("bttv", false)]);
}

/// Unset, the tallest video downloaded is 1080p (settings.rs
/// `DEFAULT_VIDEO_HEIGHT`: "1080p, the most offered"). Decided for 0.7.4: it
/// is the default on purpose, as since f238005 ("Downloaded video is 1080p
/// unless chosen otherwise, clips included", v0.4.0). The page's
/// DEFAULT_HEIGHT agrees: core pipeline.rs checks it.
#[test]
fn an_unset_video_height_is_1080() {
    assert_eq!(File::none("settings-height").load().video_height(), 1080);
    assert_eq!(read(r#"{"video_height": null}"#).video_height(), 1080);
    assert_eq!(read(r#"{"video_height": 720}"#).video_height(), 720);
}

/// A file from before codecs were a choice makes clips as they were made
/// then: the format's codec, H.264 at CRF 18 (standard) or DNxHR LB (proxy)
/// (settings.rs `clip_encoding`: "Unset, as before they were a choice").
#[test]
fn a_file_from_before_codecs_makes_clips_as_they_were_made_then() {
    // A settings.json as 0.7.1 wrote it: a format, no codec or quality.
    let mov = read(r#"{"clip_format": "mov"}"#);
    assert_eq!(mov.clip_encoding(), ClipEncoding { codec: ClipCodec::Dnxhr, quality: ClipQuality::Proxy });
    assert_eq!(read(r#"{"clip_format": "mp4"}"#).clip_encoding(), ClipEncoding::default());
    assert_eq!(read("{}").clip_encoding(), ClipEncoding { codec: ClipCodec::H264, quality: ClipQuality::Standard });
    assert_eq!(read("{}").clip_format, ClipFormat::Mp4);
}

/// The codec decides the format, whatever the page sent with it (settings.rs
/// `normalized`: "the codec decides, so a page that changes it needn't change
/// the format").
#[test]
fn the_codec_decides_the_format_whatever_the_page_sent() {
    let prores = read(r#"{"clip_format": "mp4", "clip_codec": "prores", "clip_quality": "high"}"#);
    assert_eq!((prores.clip_format, prores.clip_quality), (ClipFormat::Mov, Some(ClipQuality::High)));
    assert_eq!(read(r#"{"clip_format": "mov", "clip_codec": "h265"}"#).clip_format, ClipFormat::Mp4);
    assert_eq!(read(r#"{"clip_format": "mp4", "clip_codec": "dnxhr"}"#).clip_format, ClipFormat::Mov);
    assert_eq!(read(r#"{"clip_format": "mov", "clip_codec": "h264"}"#).clip_format, ClipFormat::Mp4);
}

/// A saved file says the codec, quality and format together, so a version that
/// reads only the format agrees with one that reads the codec (settings.rs
/// `clip_format`: "always the one `clip_codec` goes in once loaded or saved";
/// `save` applies `normalized`).
#[test]
fn a_saved_file_says_the_codec_quality_and_format_together() {
    let file = File::none("settings-encoding");
    let page_sent =
        Settings { clip_codec: Some(ClipCodec::Prores), clip_quality: Some(ClipQuality::High), ..Default::default() };
    file.saved_and_loaded(&page_sent);
    let written = file.written();
    assert_eq!(
        (&written["clip_codec"], &written["clip_quality"], &written["clip_format"]),
        (&json!("prores"), &json!("high"), &json!("mov"))
    );
    // A file from before codecs gets all three at its first save.
    let old = File::with("settings-encoding-old", r#"{"clip_format": "mov"}"#);
    old.saved_and_loaded(&old.load());
    let written = old.written();
    assert_eq!(
        (&written["clip_codec"], &written["clip_quality"], &written["clip_format"]),
        (&json!("dnxhr"), &json!("proxy"), &json!("mov"))
    );
}

/// The keyboard legend starts closed, and left open it stays open after a
/// restart (settings.rs `show_keys`: "left open, it stays open across VODs,
/// edits and launches"; CHANGELOG.md, 0.6.0, "The keyboard button opens a
/// cheat sheet.").
#[test]
fn the_keyboard_legend_starts_closed_and_stays_as_left() {
    // A settings.json as 0.5.x wrote it: no word of the legend.
    let json = r#"{"theme": "dark", "video_height": 720}"#;
    assert!(!read(json).show_keys);
    let again = left_as(json, |s| s.show_keys = true);
    assert!(again.show_keys);
    assert_eq!(again.video_height, Some(720));
    assert!(!left_as(r#"{"show_keys": true}"#, |s| s.show_keys = false).show_keys);
}

/// Asking for annotations starts on and stays as left (settings.rs
/// `ask_for_annotations`: "On unless turned off"; CHANGELOG.md, 0.7.0,
/// "Asking for annotations can be off.").
#[test]
fn asking_for_annotations_starts_on_and_stays_as_left() {
    // A settings.json as 0.6.0 wrote it: no word of annotations.
    let json = r#"{"theme": "dark", "show_keys": true}"#;
    assert!(read(json).ask_for_annotations);
    assert!(File::none("settings-annotations").load().ask_for_annotations);
    let again = left_as(json, |s| s.ask_for_annotations = false);
    assert!(!again.ask_for_annotations);
    assert!(again.show_keys);
}

/// Loading the streamers' pictures starts on and stays as left (settings.rs
/// `load_cast_pictures`: "On unless turned off"; CHANGELOG.md, 0.7.0,
/// "Streamers' pictures can be turned off.").
#[test]
fn loading_streamer_pictures_starts_on_and_stays_as_left() {
    // A settings.json as 0.6.0 wrote it: no word of pictures.
    let json = r#"{"theme": "dark", "ask_for_annotations": false}"#;
    assert!(read(json).load_cast_pictures);
    assert!(File::none("settings-pictures").load().load_cast_pictures);
    let again = left_as(json, |s| s.load_cast_pictures = false);
    assert!(!again.load_cast_pictures);
    assert!(!again.ask_for_annotations);
}

/// The notes start shown and stay as left (settings.rs `ask_before_downloading`
/// and `suggest_mov_for_resolve`: "on until its 'Don't ask again' is ticked or
/// it's turned off in Settings"; CHANGELOG.md, 0.7.1, "Settings decide which
/// notes are shown.").
#[test]
fn the_notes_start_shown_and_stay_as_left() {
    // A settings.json as 0.7.0 wrote it: no word of the notes.
    let json = r#"{"theme": "dark", "load_cast_pictures": false}"#;
    let old = read(json);
    assert!(old.ask_before_downloading && old.suggest_mov_for_resolve && old.ask_to_use_vodscription);
    let fresh = File::none("settings-notes").load();
    assert!(fresh.ask_before_downloading && fresh.suggest_mov_for_resolve && fresh.ask_to_use_vodscription);
    let again = left_as(json, |s| {
        s.ask_before_downloading = false;
        s.suggest_mov_for_resolve = false;
    });
    assert!(!again.ask_before_downloading && !again.suggest_mov_for_resolve);
    assert!(again.ask_to_use_vodscription, "each note its own");
    assert!(again.ask_for_annotations, "the offer's own switch, apart from looking up");
    assert!(!again.load_cast_pictures);
    let again = left_as(json, |s| s.use_vodscription = Some(UseVodscription::Never));
    assert!(again.ask_before_downloading && again.suggest_mov_for_resolve);
}

/// A VODscription found is used as last answered (settings.rs
/// `use_vodscription`; CHANGELOG.md, 0.7.2, "VODscription offers remember
/// your answer."): ask, always or never, kept across a restart.
#[test]
fn a_vodscription_found_is_used_as_last_answered() {
    for answer in [UseVodscription::Ask, UseVodscription::Always, UseVodscription::Never] {
        let again = left_as("{}", |s| s.use_vodscription = Some(answer));
        assert_eq!(again.use_vodscription(), answer);
    }
    assert_eq!(read("{}").use_vodscription(), UseVodscription::Ask);
}

/// A file from before the three answers reads its switch (settings.rs
/// `use_vodscription()`: "Unset, as the switch before it had it: on, asked;
/// off, never").
#[test]
fn a_file_from_before_the_three_answers_reads_its_switch() {
    assert_eq!(read(r#"{"ask_to_use_vodscription": false}"#).use_vodscription(), UseVodscription::Never);
    assert_eq!(read(r#"{"ask_to_use_vodscription": true}"#).use_vodscription(), UseVodscription::Ask);
    assert_eq!(read("{}").use_vodscription(), UseVodscription::Ask);
}

/// The old switch is written to match the answer, for a version that reads
/// only it: on only while the answer is Ask (settings.rs
/// `ask_to_use_vodscription`: "written as on only while it's `Ask`").
#[test]
fn the_old_switch_is_written_to_match_for_a_version_that_reads_only_it() {
    for (answer, asks) in [("ask", true), ("always", false), ("never", false)] {
        // Whatever the switch said, the answer decides.
        let file = File::with(
            "settings-switch",
            &format!(r#"{{"use_vodscription": "{answer}", "ask_to_use_vodscription": {}}}"#, !asks),
        );
        file.saved_and_loaded(&file.load());
        let written = file.written();
        assert_eq!(written["use_vodscription"], answer);
        assert_eq!(written["ask_to_use_vodscription"], asks, "{answer}");
    }
}

/// The theme starts as the system's (settings.rs `Theme`: default System;
/// CHANGELOG.md, 0.2.1, "Settings has a new Appearance section.": "System (as
/// before), Light or Dark"), and a choice stays.
#[test]
fn the_theme_starts_as_the_systems() {
    assert_eq!(File::none("settings-theme").load().theme, Theme::System);
    assert_eq!(read("{}").theme, Theme::System);
    for theme in [Theme::Light, Theme::Dark, Theme::System] {
        assert_eq!(left_as("{}", |s| s.theme = theme).theme, theme);
    }
}

/// What's in the settings folder besides `settings.json`, by name.
fn beside(dir: &Path) -> Vec<(String, String)> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), fs::read_to_string(e.path()).unwrap_or_default()))
        .filter(|(name, _)| name != "settings.json")
        .collect();
    found.sort();
    found
}

/// A settings file that isn't settings is set aside, as a library that won't
/// open is, so the next change doesn't save the defaults over it. Decided for
/// 0.7.4: an unreadable settings file is set aside like an unreadable library,
/// and the user told.
#[test]
fn an_unreadable_settings_file_is_set_aside_not_saved_over() {
    let dir = crate::TempDir::new("settings-unreadable");
    let path = dir.join("settings.json");
    let unreadable = r#"{"theme": "dark", "video_height": 720,"#;
    fs::write(&path, unreadable).unwrap();
    let read = Settings::read(&path).unwrap();
    assert_eq!(read.theme, Theme::System, "read as every default");
    Settings { show_keys: true, ..read }.save(&path).unwrap();
    let kept = beside(&dir);
    assert_eq!(kept.len(), 1, "one file set aside: {kept:?}");
    let (name, text) = &kept[0];
    assert!(name.starts_with("settings-broken-") && name.ends_with(".json"), "{name}");
    assert_eq!(text, unreadable, "kept as it was");
    assert!(Settings::read(&path).unwrap().show_keys, "the change is saved in its place");
    assert_eq!(Settings::taken_aside(&path), Some(dir.join(name)), "where it went, to tell the user");
    assert_eq!(Settings::taken_aside(&path), None, "told once");
}

/// Another unreadable file the same day goes beside the first, never over
/// it, as a library set aside twice in a day does (db.rs `set_aside`:
/// "`-2`… if taken").
#[test]
fn a_second_unreadable_settings_file_the_same_day_keeps_the_first() {
    let dir = crate::TempDir::new("settings-unreadable-twice");
    let path = dir.join("settings.json");
    fs::write(&path, "first").unwrap();
    Settings::read(&path).unwrap();
    fs::write(&path, "second").unwrap();
    Settings::read(&path).unwrap();
    let mut kept: Vec<_> = beside(&dir).into_iter().map(|(name, text)| (text, name.ends_with("-2.json"))).collect();
    kept.sort();
    assert_eq!(kept, [("first".to_string(), false), ("second".to_string(), true)]);
    assert!(Settings::taken_aside(&path).is_some_and(|aside| aside.to_string_lossy().ends_with("-2.json")));
}

/// A missing file, or one only a key binding of is misshapen, is read as
/// it is, and nothing is set aside (`bindings`: "rather than every binding
/// going with it").
#[test]
fn a_missing_or_readable_settings_file_is_not_set_aside() {
    let dir = crate::TempDir::new("settings-readable");
    let path = dir.join("settings.json");
    assert_eq!(Settings::read(&path).unwrap().theme, Theme::System);
    fs::write(&path, r#"{"theme": "dark", "key_bindings": {"undo": "Ctrl+q"}}"#).unwrap();
    assert_eq!(Settings::read(&path).unwrap().theme, Theme::Dark);
    assert_eq!(beside(&dir), []);
    assert_eq!(Settings::taken_aside(&path), None);
}

/// The settings files earlier versions wrote (tests/e2e/fixtures, as the
/// upgrade scenarios start from them) are read, never set aside.
#[test]
fn the_settings_files_earlier_versions_wrote_are_not_set_aside() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/e2e/fixtures");
    let mut seen = 0;
    for entry in fs::read_dir(&fixtures).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("settings-") && name.ends_with(".json")) {
            continue;
        }
        let dir = crate::TempDir::new("settings-earlier");
        let path = dir.join("settings.json");
        fs::copy(entry.path(), &path).unwrap();
        Settings::read(&path).unwrap();
        assert_eq!(Settings::taken_aside(&path), None, "{name}");
        assert!(path.exists(), "{name}");
        seen += 1;
    }
    assert!(seen >= 5, "the fixtures were found: {seen}");
}

/// Settings that can't be read just now may be whole, so they stay where they
/// are: neither set aside nor saved over, and as they were once they can be
/// read again. The app's work goes by the defaults meanwhile (settings.rs
/// `load`: "a file it can't read stays where it is"; `save`: "A file that
/// can't be read isn't written over"). (No permission stands for a lock or a
/// disk error.)
#[cfg(unix)]
#[test]
fn settings_that_cant_be_read_just_now_stay_as_they_are() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::TempDir::new("settings-denied");
    let path = dir.join("settings.json");
    fs::write(&path, r#"{"theme": "dark"}"#).unwrap();
    let may = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    may(0o000);
    if fs::read(&path).is_ok() {
        return; // running as root: the file can't be made unreadable
    }
    let meanwhile = Settings::load(&path);
    assert_eq!(meanwhile.theme, Theme::System);
    assert_eq!(beside(&dir), [], "a file that may be whole set aside");
    let saved = Settings { show_keys: true, ..meanwhile }.save(&path);
    assert!(saved.is_err(), "saved over settings that weren't read");
    may(0o600);
    assert_eq!(Settings::load(&path).theme, Theme::Dark);
    assert_eq!(Settings::taken_aside(&path), None);
}

/// The page is told settings can't be read just now, rather than given the
/// defaults, which it would save over them (settings.rs `read`: "that's an
/// error, never the defaults"). (A folder in the file's place is a read error
/// on every system.)
#[test]
fn settings_that_cant_be_read_just_now_are_an_error_to_the_page() {
    let dir = crate::TempDir::new("settings-unread");
    let path = dir.join("settings.json");
    fs::create_dir(&path).unwrap();
    let error = format!("{:#}", Settings::read(&path).unwrap_err());
    assert!(error.starts_with("Your settings can't be read: "), "{error}");
    assert_eq!(format!("{:#}", Settings::default().save(&path).unwrap_err()), error);
    assert!(path.is_dir(), "it was moved");
    assert_eq!(Settings::taken_aside(&path), None);
    fs::remove_dir(&path).unwrap();
    assert_eq!(Settings::read(&path).unwrap().theme, Theme::System, "read once it can be");
}

/// Damaged settings that can't be set aside are an error too, and stay as
/// they were (settings.rs `read`: "One that can't be read just now, or set
/// aside, may be whole").
#[cfg(unix)]
#[test]
fn damaged_settings_that_cant_be_set_aside_are_an_error_and_stay() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::TempDir::new("settings-stuck");
    let path = dir.join("settings.json");
    fs::write(&path, "{").unwrap();
    let may_write = |mode| fs::set_permissions(&*dir, fs::Permissions::from_mode(mode)).unwrap();
    may_write(0o500);
    if fs::write(dir.join("probe"), "").is_ok() {
        return; // running as root: nothing stops the rename
    }
    let read = Settings::read(&path);
    may_write(0o700);
    assert!(read.is_err(), "the defaults, to be saved over it: {read:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    assert_eq!(Settings::taken_aside(&path), None);
}

/// Settings damaged while the app runs are left for the page's next read,
/// which tells the user: the app's work, which can't, only goes by the
/// defaults (settings.rs `load`: "It can't tell the user, so a file it can't
/// read stays where it is, for `read` to look at").
#[test]
fn damaged_settings_wait_for_the_page_to_be_set_aside_and_told_of() {
    let dir = crate::TempDir::new("settings-damaged-later");
    let path = dir.join("settings.json");
    fs::write(&path, "{").unwrap();
    assert_eq!(Settings::load(&path).theme, Theme::System);
    assert_eq!(beside(&dir), [], "set aside with nobody to say so");
    Settings::read(&path).unwrap();
    assert!(Settings::taken_aside(&path).is_some());
}

/// While the settings can't be read, the file host isn't asked about VODs:
/// the user may have turned that off (settings.rs `may_ask`).
#[test]
fn settings_that_cant_be_read_are_no_leave_to_ask_the_file_host() {
    let dir = crate::TempDir::new("settings-may-ask");
    let path = dir.join("settings.json");
    assert!(Settings::may_ask(&path), "on unless turned off");
    for off in [r#"{"ask_for_annotations": false}"#, r#"{"ask_for_annotations": false"#] {
        fs::write(&path, off).unwrap();
        assert!(!Settings::may_ask(&path), "{off}");
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(!Settings::may_ask(&path));
}

/// Settings just saved are whole after a power cut, not an empty file read as
/// damaged (settings.rs `write_over`: "on the disk itself (`db::flush_file`),
/// and only then in its place").
#[test]
fn settings_just_saved_outlast_a_power_cut() {
    let library = crate::testkit::library::Library::new();
    let path = library.paths.settings();
    let cut = crate::testkit::library::PowerCut::coming(&library.paths);
    Settings { theme: Theme::Dark, ..Settings::default() }.save(&path).unwrap();
    cut.reaches(&path);
    assert_eq!(Settings::load(&path).theme, Theme::Dark);
}

/// A clip's encoding goes in the file its codec does (settings.rs
/// `ClipEncoding::format`: "The file it goes in"; `ClipCodec::format`).
#[test]
fn a_clip_encoding_goes_in_the_file_its_codec_does() {
    let of = |codec| ClipEncoding { codec, quality: ClipQuality::Standard }.format();
    assert_eq!(
        [ClipCodec::H264, ClipCodec::H265, ClipCodec::Dnxhr, ClipCodec::Prores].map(of),
        [ClipFormat::Mp4, ClipFormat::Mp4, ClipFormat::Mov, ClipFormat::Mov]
    );
}

/// Settings › Encoding names each codec as the app's messages do
/// (`ClipCodec::name`: "Its name as Settings › Encoding shows it (the
/// page's `CODEC_NAMES`)"): one table, which dragout.test.mjs reads too.
#[test]
fn a_codec_is_named_as_the_page_names_it() {
    let rule = crate::tests::shared_rule::SharedRule::read(include_str!("../../tests/data/rule-codec-name.json"));
    let named: Vec<Value> =
        ClipCodec::ALL.iter().map(|codec| json!({ "codec": codec, "name": codec.name() })).collect();
    assert_eq!(named, rule.list("cases"));
}

/// Spec 21: each settings file a release left (tests/e2e/fixtures,
/// `testkit::Released`) reads in this version with the values it holds:
/// "the settings kept their values, and have no key bindings"
/// (tests/e2e/fixtures/upgrade-matrix.mjs header; e2e upgrade.mjs and
/// upgrade-0.5.0.mjs check the dark theme those two releases left). One test
/// per release.
mod every_released_settings_file_reads_with_its_values {
    use super::*;

    /// Release `version`'s settings file as this version reads it: on the
    /// CPU, in `theme`, the emote providers in the order `emotes` and each
    /// off, at `video_height`, making clips as `clip_format`, with no key
    /// bindings.
    fn reads(version: &str, theme: Theme, emotes: [&str; 3], video_height: Option<u32>, clip_format: ClipFormat) {
        let released = crate::testkit::Released::new(version);
        let settings = Settings::load(&released.settings);
        let providers: Vec<(&str, bool)> = settings.emote_providers.0.iter().map(|p| (p.id.as_str(), p.on)).collect();
        assert_eq!(
            (settings.device, settings.theme, providers, settings.video_height, settings.clip_format),
            (Device::Cpu, theme, emotes.map(|id| (id, false)).to_vec(), video_height, clip_format),
            "{version}"
        );
        assert!(settings.key_bindings.is_empty(), "{version}: {:?}", settings.key_bindings);
    }

    #[test]
    fn v0_3_0() {
        reads("0.3.0", Theme::Dark, ["7tv", "bttv", "ffz"], None, ClipFormat::Mp4);
    }

    #[test]
    fn v0_4_0() {
        reads("0.4.0", Theme::Light, ["ffz", "7tv", "bttv"], Some(720), ClipFormat::Mov);
    }

    #[test]
    fn v0_5_0() {
        reads("0.5.0", Theme::Dark, ["7tv", "bttv", "ffz"], None, ClipFormat::Mp4);
    }

    #[test]
    fn v0_5_1() {
        reads("0.5.1", Theme::Light, ["ffz", "7tv", "bttv"], Some(720), ClipFormat::Mov);
    }

    #[test]
    fn v0_5_2_dev() {
        reads("0.5.2-dev", Theme::Light, ["ffz", "7tv", "bttv"], Some(720), ClipFormat::Mov);
    }

    /// 0.7.3's, nearly every setting changed from its default, key bindings
    /// too (make-0.7.3-library.mjs): each reads as the file has it.
    #[test]
    fn v0_7_3() {
        let released = crate::testkit::Released::new("0.7.3");
        let left: Value = serde_json::from_slice(&std::fs::read(&released.settings).unwrap()).unwrap();
        let read = json!(Settings::load(&released.settings));
        for (setting, value) in left.as_object().unwrap() {
            assert_eq!(&read[setting], value, "{setting}");
        }
        let keys = json!({"mark.highlight": ["h", "Shift+H"], "play.toggle": ["p"], "seek.back10": []});
        assert_eq!(read["key_bindings"], keys);
    }
}

/// What a settings file holds besides `settings.json`, and whether it's there.
fn left_alone(file: &File) -> (Vec<(String, String)>, bool) {
    (beside(&file.dir), file.path.exists())
}

/// Each setting is read on its own: a value a later version wrote that this
/// one doesn't know (a fifth codec, a fourth theme) loses only itself, and
/// the file isn't set aside (settings.rs `read`: "a value this version
/// doesn't know (a codec or theme a later version adds) or of the wrong type
/// loses only itself"). Decided for 0.7.4: each setting read on its own, an
/// unknown or unreadable value dropping only itself.
#[test]
fn a_value_a_newer_version_wrote_loses_only_itself() {
    let file = File::with(
        "settings-newer-value",
        r#"{"theme": "dark", "video_height": 720, "show_keys": true, "clip_codec": "av1", "clip_quality": "high"}"#,
    );
    let loaded = file.load();
    assert_eq!((loaded.theme, loaded.video_height, loaded.show_keys), (Theme::Dark, Some(720), true));
    assert_eq!(loaded.clip_encoding(), ClipEncoding { codec: ClipCodec::H264, quality: ClipQuality::High });
    assert_eq!(left_alone(&file), (vec![], true), "not set aside");
    assert_eq!(Settings::taken_aside(&file.path), None);
    let loaded = read(r#"{"theme": "sepia", "use_vodscription": "sometimes", "ask_to_use_vodscription": false}"#);
    assert_eq!(loaded.theme, Theme::System);
    assert_eq!(loaded.use_vodscription(), UseVodscription::Never, "read from the switch before it");
}

/// A value of the wrong type (the file edited by hand) loses only itself
/// (settings.rs `read`: "or of the wrong type loses only itself").
#[test]
fn a_value_of_the_wrong_type_loses_only_itself() {
    let file = File::with(
        "settings-wrong-type",
        r#"{"theme": "light", "video_height": "tall", "show_keys": "yes", "ask_for_annotations": false, "device": null}"#,
    );
    let loaded = file.load();
    assert_eq!((loaded.theme, loaded.ask_for_annotations), (Theme::Light, false));
    assert_eq!((loaded.video_height, loaded.show_keys, loaded.device), (None, false, Device::Cpu));
    assert_eq!(left_alone(&file), (vec![], true), "not set aside");
}

/// A setting this version doesn't have (one a later version added) loses
/// only itself (settings.rs `read_each`: "every key this version doesn't
/// have").
#[test]
fn an_unknown_setting_loses_only_itself() {
    let file = File::with("settings-unknown-key", r#"{"theme": "dark", "captions_size": 3, "show_keys": true}"#);
    let loaded = file.load();
    assert_eq!((loaded.theme, loaded.show_keys), (Theme::Dark, true));
    assert_eq!(left_alone(&file), (vec![], true), "not set aside");
}

/// What this version left out is written back as it was when another
/// setting changes, for the later version that wrote it; a setting the user
/// changes is written as changed (settings.rs `kept_from`: "Each is written
/// back as it was unless the user changed that setting since").
#[test]
fn what_a_newer_version_wrote_is_kept_until_its_setting_changes() {
    let file = File::with(
        "settings-newer-kept",
        r#"{"theme": "sepia", "clip_codec": "av1", "clip_format": "mkv", "captions_size": 3, "video_height": "tall"}"#,
    );
    file.saved_and_loaded(&Settings { show_keys: true, ..file.load() });
    let written = file.written();
    assert_eq!(written["show_keys"], true, "the change is saved");
    for (key, was) in [("theme", json!("sepia")), ("clip_codec", json!("av1")), ("clip_format", json!("mkv"))] {
        assert_eq!(written[key], was, "{key}");
    }
    assert_eq!((&written["captions_size"], &written["video_height"]), (&json!(3), &json!("tall")));
    file.saved_and_loaded(&Settings {
        theme: Theme::Light,
        clip_codec: Some(ClipCodec::Prores),
        video_height: Some(720),
        ..file.load()
    });
    let written = file.written();
    assert_eq!(
        (&written["theme"], &written["clip_codec"], &written["clip_format"], &written["video_height"]),
        (&json!("light"), &json!("prores"), &json!("mov"), &json!(720))
    );
    assert_eq!(written["captions_size"], 3, "a setting this version doesn't have stays");
    assert_eq!(file.load().theme, Theme::Light);
}

/// An emote provider a later version added (an id this version doesn't
/// know) stays in the file, in its place, when another setting changes; once
/// the user changes the providers, they're written as changed (settings.rs
/// `read_each`: "A setting that reads only in part ... is read as far as it
/// can be, and left out too, as it was written"; `kept_from`: "Each is written back as it was unless the
/// user changed that setting since").
#[test]
fn a_later_versions_emote_provider_is_kept_until_the_providers_change() {
    let providers = json!([{"id": "kick7", "on": true}, {"id": "7tv", "on": true}, {"id": "bttv", "on": false}, {"id": "ffz", "on": false}]);
    let file =
        File::with("settings-newer-provider", &json!({"theme": "system", "emote_providers": providers}).to_string());
    let loaded = file.load();
    assert_eq!(loaded.emote_providers.enabled(), ["7tv"], "read as far as it can be");
    file.saved_and_loaded(&Settings { theme: Theme::Dark, ..loaded });
    let written = file.written();
    assert_eq!((&written["theme"], &written["emote_providers"]), (&json!("dark"), &providers));
    let mut changed = file.load();
    changed.emote_providers.0[0].on = false;
    file.saved_and_loaded(&changed);
    let ids: Vec<_> = file.written()["emote_providers"].as_array().unwrap().iter().map(|p| p["id"].clone()).collect();
    assert_eq!(ids, [json!("7tv"), json!("bttv"), json!("ffz")]);
}

/// A key binding in a shape a later version writes stays in the file when
/// another setting changes; once the user changes the bindings, they're
/// written as changed (settings.rs `read_each`: "A setting that reads only
/// in part ... is read as far as it can be, and left out too, as it was
/// written").
#[test]
fn a_key_binding_in_a_later_shape_is_kept_until_the_bindings_change() {
    let bindings = json!({"play.toggle": ["p"], "seek.back": {"keys": ["j"], "repeat": true}});
    let file = File::with("settings-newer-binding", &json!({"key_bindings": bindings}).to_string());
    let loaded = file.load();
    assert_eq!(loaded.key_bindings.keys().collect::<Vec<_>>(), ["play.toggle"], "read as far as it can be");
    file.saved_and_loaded(&Settings { show_keys: true, ..loaded });
    let written = file.written();
    assert_eq!((&written["show_keys"], &written["key_bindings"]), (&json!(true), &bindings));
    let mut changed = file.load();
    changed.key_bindings.insert("mute.toggle".to_string(), vec!["m".to_string()]);
    file.saved_and_loaded(&changed);
    assert_eq!(file.written()["key_bindings"], json!({"play.toggle": ["p"], "mute.toggle": ["m"]}));
}
