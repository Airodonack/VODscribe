//! The sound keeps to what plays: it goes where a seek does without waiting
//! for the place left, plays footage that came in while it was queued ahead,
//! and comes to the timeline's end over any number of joins. A stand-in output
//! (`sound::stand_in`) takes the samples in real time, so the time follows it
//! as it would a device's, and keeps what it played; it's the whole process's,
//! so the tests take turns.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use common::{Heard, TempDir, ffmpeg, or_skip, run, small};
use vodscribe_core::footage::Source;
use vodscribe_core::testkit::{Ffmpeg, Gate, eventually};
use vodscribe_player::clock::Player;
use vodscribe_player::sound::stand_in;
use vodscribe_player::timeline::{Stretch, Timeline};

/// The stand-in chosen, for one test at a time.
fn stand_in() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    stand_in::choose();
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A seek while playing, made while the sound of the one before it is still
/// being looked for (a file is read on to its next sound, however far that
/// is), plays on from its own place (decode.rs `Stream::recv_while`: "waited
/// for only as long as it's `wanted`"; clock.rs `still_playing`: "not paused,
/// sought, quit").
#[test]
fn a_seek_does_not_wait_for_the_sound_of_the_one_before_it() {
    let _one = stand_in();
    let dir = TempDir::new("sound-again");
    let fake = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let heard = Heard::new(Player::open_file(fake.path(), &small(&dir, 20.0)).unwrap());
    let player = &heard.player;
    player.play();
    eventually("playing", || player.running() && player.time() > 0.1);

    // Neither the picture nor the sound at 0:10 comes: the gate stays shut.
    let gate = Gate::new();
    fake.holds_decodes(&gate);
    player.seek(10.0);
    gate.reached();
    fake.works();
    player.seek(5.0);
    eventually("the time running on from 0:05", || player.time() > 5.1);
    assert!(player.time() < 10.0);
}

/// A tone 12 s long over a grey picture, in `dir`; None if ffmpeg couldn't make it.
fn tone(dir: &Path) -> Option<PathBuf> {
    let path = dir.join("tone.mkv");
    let (picture, sound) = ("color=gray:s=64x36:r=30:d=12", "sine=frequency=440:sample_rate=48000:duration=12");
    let inputs = ["-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", sound];
    run(&[&inputs[..], &["-c:v", "png", "-c:a", "pcm_s16le", path.to_str().unwrap()]].concat()).then_some(path)
}

/// The longest silence in `heard`, in seconds: a tone passes through none
/// but for a sample or two at a time.
fn silence(heard: &[f32]) -> f64 {
    let longest = heard.split(|s| s.abs() > 0.005).map(<[f32]>::len).max().unwrap_or_default();
    longest as f64 / stand_in::RATE as f64
}

/// A VOD played as it comes in keeps its sound, though each time more of it
/// comes in the sound is queued past the footage there was (clock.rs
/// `take_up`: "what's queued beyond where it plays the same is taken back, and
/// what plays there now comes next"; CHANGELOG.md, 0.7.4 Fixes: "Sound stays
/// while a video downloads.").
#[test]
fn sound_goes_on_into_footage_that_came_in_just_ahead_of_it() {
    let _one = stand_in();
    let dir = TempDir::new("grows");
    let Some(file) = or_skip(tone(&dir), "a tone") else { return };
    let source = Source { path: file, offset: 0.0, section: None };
    let to = |end: f64| Timeline::covering(600.0, vec![(0.0, end, source.clone())]);
    let player = Player::open(ffmpeg(), to(2.0)).unwrap();
    player.set_waits_for_footage(true);
    stand_in::listen();
    player.play();
    for end in 2..6 {
        // Half a second is queued ahead of the time: the sound of what was in
        // is all queued by now, and silence after it.
        eventually("nearly all that's in played", || player.time() > end as f64 - 0.3);
        player.set_timeline(to(end as f64 + 1.0));
    }
    eventually("the last of it", || player.time() > 5.7);
    let heard = stand_in::heard();
    let seconds = heard.len() as f64 / stand_in::RATE as f64;
    assert!(seconds > 5.0, "only {seconds:.2} s heard");
    assert!(silence(&heard) < 0.05, "{:.2} s of silence in {seconds:.2} s of a tone", silence(&heard));
}

/// Footage found for an edit's next piece just before it plays is heard from
/// its start, as it's seen (`take_up`, as above).
#[test]
fn a_piece_whose_footage_comes_just_before_it_is_heard() {
    let _one = stand_in();
    let dir = TempDir::new("next-piece");
    let Some(file) = or_skip(tone(&dir), "a tone") else { return };
    let source = Source { path: file, offset: 0.0, section: None };
    let piece = |id: i64, at: f64, source: Option<Source>, from: f64| Stretch {
        at,
        length: 2.0,
        piece_id: Some(id),
        source,
        from,
        sound: None,
    };
    let first = piece(1, 0.0, Some(source.clone()), 0.0);
    let player =
        Player::open(ffmpeg(), Timeline::from_stretches(vec![first.clone(), piece(2, 2.0, None, 0.0)])).unwrap();
    stand_in::listen();
    player.play();
    eventually("nearly at the join", || player.time() > 1.7);
    player.set_timeline(Timeline::from_stretches(vec![first, piece(2, 2.0, Some(source), 6.0)]));
    eventually("played into the second", || player.time() > 3.5);
    let heard = stand_in::heard();
    assert!(silence(&heard) < 0.05, "{:.2} s of silence", silence(&heard));
}

/// An edit of many pieces plays to its very end, though none of them is a
/// whole number of samples long (clock.rs `Queued`: "what each stretch's end
/// is rounded by doesn't add up over the joins").
#[test]
fn an_edit_of_many_pieces_plays_to_its_end() {
    let _one = stand_in();
    // A thousand, each 0.49 of a sample over 48: 10 ms in all.
    let length = 48.49 / stand_in::RATE as f64;
    let pieces = (0..1000).map(|n| Stretch {
        at: n as f64 * length,
        length,
        piece_id: Some(n),
        source: None,
        from: 0.0,
        sound: None,
    });
    let heard = Heard::new(Player::open(ffmpeg(), Timeline::from_stretches(pieces.collect())).unwrap());
    heard.player.play();
    heard.ended();
    assert!(!heard.player.playing());
}
