//! The sound output going away while playing (a USB headset unplugged, a
//! device disabled): the time, which follows the sound's count, must go on.
//! Run by hand where an output can be taken away, with commands that do it:
//!
//!   VODSCRIBE_SOUND_OFF='<command>' VODSCRIBE_SOUND_ON='<command>' \
//!     cargo test -p vodscribe-player --test sound_loss -- --ignored --nocapture
//!
//! (Windows, as an administrator, through powershell: Disable-PnpDevice /
//! Enable-PnpDevice on the sound card, `Get-PnpDevice -Class MEDIA`. The
//! speakers' AudioEndpoint alone isn't enough: a stream already open on it
//! plays on.) `sound_device.rs` says the same of a stand-in, on every run.

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::TempDir;
use vodscribe_player::clock::{Event, Player};

fn shell(command: &str) {
    let status = if cfg!(windows) {
        Command::new("powershell").args(["-NoProfile", "-Command", command]).status()
    } else {
        Command::new("sh").args(["-c", command]).status()
    };
    assert!(status.is_ok_and(|s| s.success()), "{command} failed");
}

/// The time goes on when the sound output goes away while playing (sound.rs:
/// "With no output to be had ... there's no sound and the player keeps
/// time by the computer's clock").
#[test]
#[ignore = "takes the sound output away: run by hand"]
fn the_time_goes_on_when_the_sound_output_goes() {
    let off = std::env::var("VODSCRIBE_SOUND_OFF").expect("VODSCRIBE_SOUND_OFF: a command taking the output away");
    let on = std::env::var("VODSCRIBE_SOUND_ON").expect("VODSCRIBE_SOUND_ON: a command bringing it back");
    let dir = TempDir::new("sound-loss");
    let file = dir.join("tone.mkv");
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=gray:s=160x90:r=30:d=40"])
        .args(["-f", "lavfi", "-i", "sine=f=440:d=40", "-c:v", "png", "-c:a", "pcm_s16le"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(made.success());

    let player = Player::open_file(Path::new("ffmpeg"), &file).unwrap();
    let (tx, rx) = mpsc::channel();
    player.on_frame(Box::new(move |event| {
        let _ = tx.send(event);
    }));
    player.play();
    while rx.recv_timeout(Duration::from_secs(10)).is_ok_and(|e| e != Event::Running) {}
    assert!(player.has_sound(), "no sound output to take away");
    std::thread::sleep(Duration::from_secs(2));
    let before = player.time();
    println!("playing through an output, at {before:.2} s; taking it away");
    shell(&off);
    let took = Instant::now();
    std::thread::sleep(Duration::from_secs(4));
    let after = player.time();
    let went = !player.has_sound();
    shell(&on);
    let moved = after - before;
    println!("{:.1} s later the time is {after:.2} s ({moved:.2} s on)", took.elapsed().as_secs_f64());
    println!("{}", if went { "no output was left" } else { "it played on to an output" });
    // One that's back is found while it plays, within a few seconds.
    let back = Instant::now();
    while !player.has_sound() && back.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let sound = player.has_sound();
    println!("with it back: {}, after {:.1} s", if sound { "sound" } else { "none" }, back.elapsed().as_secs_f64());
    assert!(moved > 3.0, "the time stood when the sound output went: {moved:.2} s in 4 s");
    assert!(sound, "the output that's back isn't played to");
}
