//! The specs of the timeline's layers at their seam: `load` and `save` on
//! `layers.json`, and `defaults`. The files are the ones each version wrote.

use super::*;

use std::fs;

use crate::TempDir;

/// The timeline a new library starts with.
fn fresh() -> Timeline {
    Timeline { layers: defaults(), events: Vec::new(), marks: MarkSources::default() }
}

/// 0.2.0: "Timeline layers mark the moments you care about: laughter, hype
/// and "clip it" to start, or any words and emotes".
#[test]
fn a_new_library_starts_with_laughter_hype_and_clip_it_layers() {
    let names: Vec<_> = defaults().into_iter().map(|l| l.name).collect();
    assert_eq!(names, ["Laughter", "Hype", "Clip it"]);
    for layer in defaults() {
        assert!(!layer.terms.is_empty(), "{} has no words", layer.name);
        assert_eq!(layer.channel, None, "{} is for one channel", layer.name);
    }
}

/// `load`: "The saved timeline, or the default layers (and no events) if
/// there's none yet".
#[test]
fn with_nothing_saved_the_starting_layers_show_and_no_events() {
    let dir = TempDir::new("layers");
    assert_eq!(load(&dir.join("layers.json")).unwrap(), fresh());
}

/// 0.2.0: "any words and emotes, for every channel or one"; `Term::emote`:
/// "The emote's image, when the term was added as one".
#[test]
fn a_layer_keeps_its_words_emotes_and_channel() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    let mut mine = fresh();
    mine.layers[0].channel = Some(Channel { platform: "kick".into(), channel: "Barky".into() });
    let emote = Some("https://files.kick.com/emotes/1/fullsize".into());
    mine.layers[0].terms.push(Term { text: "barkylol".into(), emote });
    mine.layers[1].visible = true;
    mine.layers[2].name = "Renamed".into();
    save(&path, &mine).unwrap();
    assert_eq!(load(&path).unwrap(), mine);
}

/// The chat events drawn (`Timeline::events`: subs, gifts, tips) are saved
/// with the layers.
#[test]
fn the_chat_events_drawn_are_kept() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    let mut mine = fresh();
    mine.events = vec![Kind::Sub, Kind::Gift, Kind::Tip];
    save(&path, &mine).unwrap();
    assert_eq!(load(&path).unwrap().events, [Kind::Sub, Kind::Gift, Kind::Tip]);
    mine.events = Vec::new();
    save(&path, &mine).unwrap();
    assert!(load(&path).unwrap().events.is_empty(), "turning every event off sticks");
}

/// `MarkSources`: "Whose chapters and highlights are shown: the user's own,
/// those an annotations import brought. Both, at first."
#[test]
fn whose_marks_are_shown_is_kept_and_both_at_first() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    assert_eq!(load(&path).unwrap().marks, MarkSources { user: true, imported: true });
    let mut mine = fresh();
    for marks in [
        MarkSources { user: false, imported: true },
        MarkSources { user: true, imported: false },
        MarkSources { user: false, imported: false },
    ] {
        mine.marks = marks;
        save(&path, &mine).unwrap();
        assert_eq!(load(&path).unwrap().marks, marks);
    }
}

/// `MarkSources` (`#[serde(default)]`): a kind the file says nothing of is
/// shown, as at first.
#[test]
fn a_kind_of_marks_the_file_says_nothing_of_is_shown() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    fs::write(&path, r#"{"layers": [], "marks": {"user": false}}"#).unwrap();
    assert_eq!(load(&path).unwrap().marks, MarkSources { user: false, imported: true });
    fs::write(&path, r#"{"layers": [], "marks": {"imported": false}}"#).unwrap();
    assert_eq!(load(&path).unwrap().marks, MarkSources { user: true, imported: false });
}

/// 0.6.0's file had layers and events and no word of marks: both are shown
/// (`load`: "Reads the plain list of layers the file held before event
/// toggles too"; `Timeline::marks`).
#[test]
fn a_file_from_before_marks_could_be_hidden_shows_both() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    fs::write(&path, r#"{"layers": [], "events": ["sub"]}"#).unwrap();
    let timeline = load(&path).unwrap();
    assert_eq!(timeline.events, [Kind::Sub]);
    assert_eq!(timeline.marks, MarkSources { user: true, imported: true });
}

/// `load`: "Reads the plain list of layers the file held before event
/// toggles too."
#[test]
fn a_file_that_was_just_the_list_of_layers_is_read() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    fs::write(&path, serde_json::to_string(&defaults()[..1]).unwrap()).unwrap();
    assert_eq!(load(&path).unwrap(), of(defaults()[..1].to_vec()));
}

/// A file that can't be read gives the starting layers and is set aside, as
/// an unreadable settings file is, so the next change isn't saved over it
/// (CHANGELOG.md, 0.7.4 Fixes: "Damaged settings are kept, not overwritten.";
/// `load`: "A file that isn't layers (damaged, cut short) is set aside").
#[test]
fn an_unreadable_layers_file_is_set_aside_not_saved_over() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    // One cut short, one that isn't text, and one that isn't layers.
    for (n, unreadable) in
        [&br#"{"layers": [{"id": "a1", "name": "Mine""#[..], b"\xff\xfe{}", b"{}"].into_iter().enumerate()
    {
        fs::write(&path, unreadable).unwrap();
        assert_eq!(load(&path).unwrap(), fresh());
        let changed = Timeline { events: vec![Kind::Sub], ..fresh() };
        save(&path, &changed).unwrap();
        assert_eq!(load(&path).unwrap(), changed, "the change is saved in its place");
        let aside = taken_aside(&path).expect("where it went, to tell the user");
        assert_eq!(taken_aside(&path), None, "told once");
        assert_eq!(fs::read(&aside).unwrap(), unreadable, "kept as it was");
        let name = aside.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("layers-broken-") && name.ends_with(".json"), "{name}");
        assert_eq!(fs::read_dir(&*dir).unwrap().count(), n + 2, "each kept beside the last");
    }
}

/// A file that's missing, or an earlier version's plain list, is read as it
/// is, and nothing is set aside (`load`).
#[test]
fn a_missing_or_earlier_layers_file_is_not_set_aside() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    load(&path).unwrap();
    fs::write(&path, serde_json::to_string(&defaults()).unwrap()).unwrap();
    load(&path).unwrap();
    assert_eq!(taken_aside(&path), None);
    assert!(path.exists());
}

/// A file there that can't be read just now, as one another program has
/// locked, is an error, not the starting layers: it may be whole, so it's
/// neither set aside nor saved over (`load`: "that's an error, never the
/// default layers"; `save`: "A file that can't be read isn't written over").
/// (A folder in its place is a read error on every system.)
#[test]
fn layers_that_cant_be_read_just_now_are_an_error_and_stay() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    fs::create_dir(&path).unwrap();
    let error = format!("{:#}", load(&path).unwrap_err());
    assert!(error.starts_with("Your timeline layers can't be read: "), "{error}");
    assert_eq!(format!("{:#}", save(&path, &fresh()).unwrap_err()), error);
    assert_eq!(taken_aside(&path), None);
    assert!(path.is_dir(), "it was moved");
    fs::remove_dir(&path).unwrap();
    let mine = of(defaults()[..1].to_vec());
    save(&path, &mine).unwrap();
    assert_eq!(load(&path).unwrap(), mine, "read once it can be");
}

/// A damaged file that can't be set aside is an error too, and stays as it
/// was (`load`: "One that can't be read just now ..., or set aside, ...").
#[cfg(unix)]
#[test]
fn damaged_layers_that_cant_be_set_aside_are_an_error_and_stay() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    fs::write(&path, "{").unwrap();
    let may_write = |mode| fs::set_permissions(&*dir, fs::Permissions::from_mode(mode)).unwrap();
    may_write(0o500);
    if fs::write(dir.join("probe"), "").is_ok() {
        return; // running as root: nothing stops the rename
    }
    let read = load(&path);
    may_write(0o700);
    assert!(read.is_err(), "the starting layers, to be saved over it: {read:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    assert_eq!(taken_aside(&path), None);
}

/// An event kind a later version added loses only itself: the rest is read,
/// the file isn't moved away, and the kind is still in it after a change here
/// (`parse`: "its layers read, and only a kind or a key is new"; `save`:
/// "keeping what `load` left out of it for the version that wrote it").
#[test]
fn an_event_kind_a_later_version_added_loses_only_itself() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    let text = serde_json::json!({ "layers": &defaults()[..1], "events": ["raid", "sub"] }).to_string();
    fs::write(&path, &text).unwrap();
    let mut read = load(&path).unwrap();
    assert_eq!(read, Timeline { events: vec![Kind::Sub], ..of(defaults()[..1].to_vec()) });
    assert_eq!(taken_aside(&path), None);
    assert_eq!(fs::read_to_string(&path).unwrap(), text, "reading changed the file");
    read.events = vec![Kind::Tip];
    save(&path, &read).unwrap();
    let written: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(written["events"], serde_json::json!(["tip", "raid"]));
    assert_eq!(load(&path).unwrap(), read);
}

/// A layer copied in the file by hand, its id left as it was, gets an id of
/// its own, the same at each read, and a term written twice in a layer is
/// there once; the rest is as it's written, and nothing is set aside
/// (`tell_apart`: "the page tells them apart by these, and can't draw two
/// alike").
#[test]
fn layers_and_terms_written_twice_by_hand_are_told_apart() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    let mut mine = defaults();
    mine[2].id = "laughter-2".into();
    mine.extend([mine[0].clone(), mine[0].clone()]);
    mine[3].name = "Mine".into();
    let twice = mine[0].terms[0].clone();
    mine[0].terms.push(twice);
    for file in [serde_json::to_value(of(mine.clone())).unwrap(), serde_json::to_value(&mine).unwrap()] {
        fs::write(&path, file.to_string()).unwrap();
        let read = load(&path).unwrap();
        let mut want = mine.clone();
        want[0].terms.pop();
        (want[3].id, want[4].id) = ("laughter-3".into(), "laughter-4".into());
        assert_eq!(read.layers, want);
        assert_eq!(load(&path).unwrap(), read, "another id at each read");
        assert_eq!(taken_aside(&path), None);
        save(&path, &read).unwrap();
        assert_eq!(load(&path).unwrap(), read);
    }
}

/// What a later version added to the file, to whose marks are shown, to a layer
/// or to one of its terms is still there after a change here, and goes with a
/// layer or a term that's deleted (`keep_unknown`).
#[test]
fn what_a_later_version_added_outlasts_a_change_here() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    let mut file = serde_json::to_value(fresh()).unwrap();
    file["order"] = serde_json::json!(["hype", "clip"]);
    file["marks"]["shared"] = false.into();
    for layer in 0..3 {
        file["layers"][layer]["opacity"] = (layer + 1).into();
        file["layers"][layer]["terms"][1]["whole"] = true.into();
    }
    file["layers"][1]["terms"][1]["emote"] = "https://cdn.7tv.app/a/1x.webp".into();
    fs::write(&path, file.to_string()).unwrap();
    let mut read = load(&path).unwrap();
    read.events = vec![Kind::Tip];
    read.marks.user = false;
    read.layers[1].visible = true;
    read.layers[1].terms.remove(0);
    read.layers[1].terms[0].emote = None;
    read.layers[2].terms.remove(1);
    read.layers.remove(0);
    save(&path, &read).unwrap();
    assert_eq!(load(&path).unwrap(), read);

    (file["events"], file["marks"]["user"]) = (serde_json::json!(["tip"]), false.into());
    file["layers"][1]["visible"] = true.into();
    file["layers"][1]["terms"].as_array_mut().unwrap().remove(0);
    file["layers"][1]["terms"][0]["emote"] = Value::Null;
    file["layers"][2]["terms"].as_array_mut().unwrap().remove(1);
    file["layers"].as_array_mut().unwrap().remove(0);
    let written: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(written, file);
}

/// 0.2.0: layers can be edited and deleted (`defaults`: "to edit or
/// delete"): deleting all of them is kept, and doesn't bring the starting
/// ones back.
#[test]
fn deleting_every_layer_sticks() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    save(&path, &fresh()).unwrap();
    save(&path, &of(Vec::new())).unwrap();
    assert!(load(&path).unwrap().layers.is_empty());
}

/// A save replaces the whole file (`save`: written beside it, then moved
/// over), leaving nothing else in the folder.
#[test]
fn a_save_leaves_only_the_file() {
    let dir = TempDir::new("layers");
    let path = dir.join("layers.json");
    save(&path, &fresh()).unwrap();
    let mut mine = fresh();
    mine.layers.truncate(1);
    save(&path, &mine).unwrap();
    let files: Vec<_> = fs::read_dir(&*dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(files, ["layers.json"]);
}

/// `save` in a folder that isn't there says so rather than saying it saved.
#[test]
fn a_save_that_cant_be_made_says_so() {
    let dir = TempDir::new("layers");
    assert!(save(&dir.join("missing").join("layers.json"), &fresh()).is_err());
}

/// Layers just saved are whole after a power cut, as the settings are
/// (`settings::write_over`).
#[test]
fn layers_just_saved_outlast_a_power_cut() {
    let library = crate::testkit::library::Library::new();
    let path = library.paths.layers();
    let cut = crate::testkit::library::PowerCut::coming(&library.paths);
    let mut mine = fresh();
    mine.layers[0].name = "Renamed".into();
    save(&path, &mine).unwrap();
    cut.reaches(&path);
    assert_eq!(load(&path).unwrap(), mine);
}
