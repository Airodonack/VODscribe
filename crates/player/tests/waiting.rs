// Footage not here yet: a site VOD's player waits for it (the time stands,
// and it says it's waiting), where an edit's passes it in black.

mod common;

use std::path::Path;
use std::time::Duration;

use common::{Heard, TempDir, ffmpeg, number, numbered, or_skip};
use vodscribe_core::footage::Source;
use vodscribe_player::clock::Player;
use vodscribe_player::timeline::{Stretch, Timeline};

/// Waits until `done` holds, or panics after `secs` seconds (under load the
/// player's threads may take a while).
fn until(what: &str, secs: u64, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Ten seconds with no footage.
fn nothing_here() -> Timeline {
    Timeline::from_stretches(vec![Stretch {
        at: 0.0,
        length: 10.0,
        piece_id: None,
        source: None,
        from: 0.0,
        sound: None,
    }])
}

/// A site's VOD's player, where its footage isn't here, stands and says
/// it's waiting; paused, it isn't waiting (clock.rs
/// `Player::set_waits_for_footage`: "Whether the time stands where the
/// footage isn't here, until it is"; CHANGELOG.md, 0.6.0: "it plays in
/// VODscribe as it comes in, waiting where it hasn't yet").
#[test]
fn the_time_waits_for_footage_where_asked_to() {
    let player = Player::open(Path::new("ffmpeg"), nothing_here()).unwrap();
    player.set_waits_for_footage(true);
    player.play();
    until("it to say it's waiting", 10, || player.waiting_for_footage());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(player.time(), 0.0, "it stands");
    player.pause();
    assert!(!player.waiting_for_footage(), "paused, it isn't waiting");
}

/// An edit's player passes footage that isn't here, in black (clock.rs
/// `Inner::waits_for_footage`: "rather than passing it in black (an
/// edit)"; CHANGELOG.md, 0.5.0: "a piece whose video file you deleted
/// outside VODscribe ... plays and renders as black and silence").
#[test]
fn otherwise_the_time_passes_where_there_is_no_footage() {
    let player = Player::open(Path::new("ffmpeg"), nothing_here()).unwrap();
    player.play();
    until("the time to run on", 10, || player.time() > 0.3);
    assert!(!player.waiting_for_footage());
}

/// Where an edit has no footage its picture is black, sought there paused or
/// played into, with nothing left on it of the piece before; then the next
/// piece's frames show (CHANGELOG.md, 0.5.0: "a piece whose video file you
/// deleted outside VODscribe ... plays and renders as black and silence").
#[test]
fn an_edits_picture_is_black_where_there_is_no_footage() {
    let dir = TempDir::new("black");
    let Some(file) = or_skip(numbered(&dir), "a numbered video") else { return };
    let source = Source { path: file, offset: 0.0, section: None };
    let stretch =
        |at: f64, length: f64, source, from: f64| Stretch { at, length, piece_id: None, source, from, sound: None };
    // A second of the video, ten with no footage, then its last second.
    let timeline = Timeline::from_stretches(vec![
        stretch(0.0, 1.0, Some(source.clone()), 0.0),
        stretch(1.0, 10.0, None, 0.0),
        stretch(11.0, 1.0, Some(source), 3.0),
    ]);
    let heard = Heard::new(Player::open(ffmpeg(), timeline).unwrap());
    let player = &heard.player;
    assert_eq!(heard.number_at(0.0), 0, "the first piece's first frame");
    player.seek(5.0);
    heard.until("black where it was sought, paused", |p| p.frame().is_none());
    player.seek(0.5);
    assert_eq!(heard.number_at(0.5), 15, "the first piece's frame there");
    player.play();
    heard.until("black where it played into", |p| p.frame().is_none());
    // On to the end of it, rather than wait it out.
    player.seek(10.8);
    heard.until("the next piece's frames", |p| p.frame().is_some_and(|f| number(&f) >= 90));
}

/// Playing into footage not here yet, a site's VOD's player stops where
/// what's here ends and waits there (clock.rs `wait_for_footage`: "it stands at the
/// stretch's start (begun again there if it ran into it)").
#[test]
fn running_into_footage_not_here_it_stops_there_and_waits() {
    let dir = TempDir::new("waiting");
    let file = dir.join("one.mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=25:duration=1"])
        .args(["-c:v", "libx264", "-f", "matroska"])
        .arg(&file)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("skipped: no ffmpeg on PATH");
        return;
    }
    // A second of footage, then nine waiting for theirs.
    let source = vodscribe_core::footage::Source { path: file, offset: 0.0, section: None };
    let timeline = Timeline::from_stretches(vec![
        Stretch { at: 0.0, length: 1.0, piece_id: None, source: Some(source), from: 0.0, sound: None },
        Stretch { at: 1.0, length: 9.0, piece_id: None, source: None, from: 0.0, sound: None },
    ]);
    let player = Player::open(Path::new("ffmpeg"), timeline).unwrap();
    player.set_waits_for_footage(true);
    player.play();
    until("it to wait where the footage ends", 20, || player.waiting_for_footage());
    std::thread::sleep(Duration::from_millis(300));
    let time = player.time();
    assert!((time - 1.0).abs() < 0.05, "it stops where the footage does: {time}");
}

/// Footage coming in while it waits plays on from where it stood, to the
/// new end, and a seek past what's in waits there too (clock.rs `wait_for_footage`:
/// "till a timeline with the footage, or a seek, starts over"; CHANGELOG.md,
/// 0.6.0: "it plays in VODscribe as it comes in, waiting where it hasn't
/// yet").
#[test]
fn footage_coming_in_while_it_waits_plays_on_from_where_it_stood() {
    let dir = TempDir::new("coming-in");
    let file = dir.join("growing.mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=25:duration=2"])
        .args(["-c:v", "libx264", "-g", "5", "-f", "matroska"])
        .arg(&file)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("skipped: no ffmpeg on PATH");
        return;
    }
    // A VOD downloading (player.rs `streamed`): one second of it in, then
    // two (the same file, read further), of ten.
    let source = vodscribe_core::footage::Source { path: file, offset: 0.0, section: Some("1-0-10000".into()) };
    let in_to = |seconds: f64| {
        Timeline::from_stretches(vec![
            Stretch { at: 0.0, length: seconds, piece_id: None, source: Some(source.clone()), from: 0.0, sound: None },
            Stretch { at: seconds, length: 10.0 - seconds, piece_id: None, source: None, from: 0.0, sound: None },
        ])
    };
    let player = Player::open(Path::new("ffmpeg"), in_to(1.0)).unwrap();
    player.set_waits_for_footage(true);
    player.play();
    until("it to wait where what's in ends", 20, || player.waiting_for_footage());
    let stood = player.time();
    assert!((stood - 1.0).abs() < 0.05, "it stands where what's in ends: {stood}");
    assert!(player.frame().is_some(), "the last frame holds");
    // More comes in: it plays on, from where it stood, to the new end.
    player.set_timeline(in_to(2.0));
    until("it to play on", 20, || player.time() > 1.2);
    until("it to wait again", 20, || player.waiting_for_footage());
    let stood = player.time();
    assert!((stood - 2.0).abs() < 0.05, "and stands where that ends: {stood}");
    // A seek past what's in waits there the same way.
    player.seek(6.0);
    until("it to wait at the seek", 20, || player.waiting_for_footage());
    std::thread::sleep(Duration::from_millis(300));
    assert!((player.time() - 6.0).abs() < 0.05, "it stands at the seek: {}", player.time());
}

/// That it waits for footage is told, played into or sought (clock.rs
/// `Event::Waiting`), so that what follows the time stands with it; and it
/// stops there from the last moment of what's here too, where no frame comes
/// any more (`run`).
#[test]
fn waiting_for_footage_is_told() {
    let dir = TempDir::new("waiting-told");
    let Some(file) = or_skip(numbered(&dir), "a numbered video") else { return };
    // The file is 4 s long: the last half second of what's said to be here
    // has no picture.
    let source = Source { path: file, offset: 0.0, section: None };
    let timeline = Timeline::covering(10.0, vec![(0.0, 4.5, source)]);
    let heard = Heard::new(Player::open(ffmpeg(), timeline).unwrap());
    let player = &heard.player;
    player.set_waits_for_footage(true);
    let waits = |p: &Player| p.waiting_for_footage() && !p.running() && p.shown().is_none();
    for from in [3.5, 4.4] {
        player.seek(from);
        player.play();
        heard.until("it to say it's waiting", |p| waits(p) && (p.time() - 4.5).abs() < 0.05);
        std::thread::sleep(Duration::from_millis(100));
        assert!((player.time() - 4.5).abs() < 0.05, "and it stands: {}", player.time());
    }
    player.pause();
    player.seek(1.0);
    assert_eq!(heard.number_at(1.0), 30);
    player.seek(7.0);
    heard.until("what waits there told", |p| p.shown().is_none());
}
