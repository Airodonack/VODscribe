//! The sound keeps to what plays: it goes where a seek does without waiting
//! for the place left. A stand-in output (`sound::stand_in`) takes the
//! samples in real time, so the time follows it as it would a device's; it's
//! chosen for the whole process, so all in this file play to it.

mod common;

use common::{Heard, TempDir, small};
use vodscribe_core::testkit::{Ffmpeg, Gate, eventually};
use vodscribe_player::clock::Player;
use vodscribe_player::sound::stand_in;

/// A seek while playing, made while the sound of the one before it is still
/// being looked for (a file is read on to its next sound, however far that
/// is), plays on from its own place (decode.rs `Stream::recv_while`: "waited
/// for only as long as it's `wanted`"; clock.rs `still_playing`: "not paused,
/// sought, quit").
#[test]
fn a_seek_does_not_wait_for_the_sound_of_the_one_before_it() {
    stand_in::choose();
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
