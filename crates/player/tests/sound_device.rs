//! The sound output going away while a player is open (headphones unplugged,
//! a sound card disabled): the time, which follows the sound's count, goes on,
//! to the output there is then or without one. On a stand-in output
//! (`sound::stand_in`), which can be unplugged; it's the whole process's, so
//! it's one test. `sound_loss.rs` does it to a real one, by hand.

mod common;

use std::time::{Duration, Instant};

use common::{Heard, TempDir, small};
use vodscribe_core::testkit::Ffmpeg;
use vodscribe_player::clock::Player;
use vodscribe_player::sound::stand_in;

/// Unplugged while playing or paused, whether the output says so or only
/// stops taking sound, playing goes on to another; where there's none, without
/// sound, and to one plugged in later (sound.rs: "An output that goes ... is
/// `lost`, and the player opens the one there is then"; clock.rs `run_sound`:
/// "Without one, the player keeps time by the computer's clock").
#[test]
fn playing_goes_on_when_the_output_goes() {
    stand_in::choose();
    let dir = TempDir::new("sound-device");
    let fake = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let heard = Heard::new(Player::open_file(fake.path(), &small(&dir, 120.0)).unwrap());
    let player = &heard.player;
    // Playing on from where it is, `sound` told: to an output, or without. Up
    // to 20 s: one that says nothing is noticed after 3 s, and one that goes
    // soon after the last is looked for again a few seconds later.
    let goes_on = |what: &str, sound: bool| {
        let (time, asked, began) = (player.time(), stand_in::asked(), Instant::now());
        let took = || stand_in::asked() > asked + 10;
        while !(player.running() && player.time() > time + 0.5 && player.has_sound() == sound && took() >= sound) {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}: it stands at {}, from {time}", player.time());
            std::thread::sleep(Duration::from_millis(10));
        }
        let ran = player.time() - time;
        assert!(ran <= began.elapsed().as_secs_f64() + 0.1, "{what}: it jumped on by {ran} s");
        assert_eq!(took(), sound, "{what}: whether an output took sound");
    };
    player.play();
    goes_on("playing", true);

    stand_in::unplug(true, true);
    goes_on("on another output", true);
    stand_in::unplug(false, true);
    goes_on("on another, the last gone without a word", true);

    player.pause();
    stand_in::unplug(true, true);
    player.play();
    goes_on("played after one went while it was paused", true);

    stand_in::unplug(true, false);
    goes_on("without an output", false);
    player.seek(60.0);
    goes_on("sought without one", false);
    stand_in::plug_in();
    goes_on("on the one plugged in", true);
}
