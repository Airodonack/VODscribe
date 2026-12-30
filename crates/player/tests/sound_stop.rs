//! The player while its sound output takes its time to stop: it answers, and
//! closes, meanwhile. The output is stopped a moment after a pause, or after
//! a file opens paused, and how long that takes is the device's to say. The
//! app asks the player on its main thread, so a wait there freezes the
//! window. A stand-in output (`sound::stand_in`) is held at a gate as it
//! stops. Alone in its file: the stand-in is chosen for the whole process.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use vodscribe_core::testkit::{Ffmpeg, Gate, Media, TempDir};
use vodscribe_player::clock::Player;
use vodscribe_player::sound::stand_in;

/// From here on the output stops only once the gate given is opened.
fn held() -> Gate {
    let gate = Gate::new();
    let stopping = gate.clone();
    stand_in::when_pausing(move || stopping.wait());
    gate
}

/// What `ask` answers, which it must while the output is held at `gate`.
fn answered<T: Send>(gate: &Gate, what: &str, ask: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|threads| {
        let (tx, rx) = mpsc::channel();
        threads.spawn(move || tx.send(ask()));
        let answer = rx.recv_timeout(Duration::from_secs(5));
        if answer.is_err() {
            // Lets the asking end, and with it the test.
            gate.open();
        }
        answer.unwrap_or_else(|_| panic!("{what} waited for the sound output to stop"))
    })
}

/// The player answers its commands while its output stops, and a Play that
/// comes meanwhile is heard once it has (sound.rs, `Output::pause`: "Stops
/// the stream while nothing plays: no more asking for samples (wakeups)
/// until `resume`"; player.rs `with` and `close` run the commands on the
/// app's main thread).
#[test]
fn the_player_answers_while_its_sound_output_stops() {
    let dir = TempDir::new("sound-stop");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let mut source = Media::video(4.0);
    let video = source.video.as_mut().unwrap();
    (video.width, video.height) = (64, 36);
    let file = dir.join("a.mkv");
    source.write(&file);
    stand_in::choose();

    // Opened, paused: the output is on its way to a stop.
    let gate = held();
    let player = Player::open_file(ffmpeg.path(), &file).unwrap();
    gate.reached();
    answered(&gate, "a seek", || player.seek(1.0));
    assert_eq!(answered(&gate, "its time", || player.time()), 1.0);
    answered(&gate, "Play", || player.play());
    gate.open();
    let began = Instant::now();
    while player.time() < 1.2 {
        assert!(began.elapsed() < Duration::from_secs(10), "it never played: {:?}", player.diagnosis());
        std::thread::sleep(Duration::from_millis(10));
    }

    // Paused, then closed as the output stops.
    let gate = held();
    player.pause();
    gate.reached();
    answered(&gate, "closing it", move || drop(player));
    gate.open();
}
