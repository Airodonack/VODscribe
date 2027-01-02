//! The specs of the audio the transcription reads: `decode` (ffmpeg's 16 kHz
//! mono samples, from a start to an end) and the `Chunker` that cuts them
//! into the chunks the worker transcribes. A spec each, named as it is said.

use super::*;
use crate::testkit::{Gate, damage, real};

/// Every kind of file the app reads decodes through ffmpeg's allowlists
/// (`tools::ffmpeg_allow`), and a container outside them doesn't, all of
/// it: a file that loses its start (FLV with "-ss 0") falls short
/// (CHANGELOG.md, 0.3.0 Fixes: "The first second or two of FLV files was
/// left out of the transcript."). Made with ffmpeg; skipped where ffmpeg
/// isn't installed.
#[test]
fn decodes_what_the_allowlists_allow() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("allowlist");
    let make = |name: &str, args: &[&str]| {
        let path = dir.join(name);
        let ok = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=3"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=3", "-shortest"])
            .args(args)
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(path)
    };
    let samples: &[(&str, &[&str])] = &[
        ("a.mp4", &["-c:v", "libx264", "-c:a", "aac"]),
        ("b.mkv", &["-c:v", "libx264", "-c:a", "libopus"]),
        ("c.webm", &["-c:v", "libvpx-vp9", "-c:a", "libopus"]),
        ("d.avi", &["-c:v", "mpeg4", "-c:a", "libmp3lame"]),
        ("e.ts", &["-c:v", "libx264", "-c:a", "aac"]),
        ("f.flv", &["-c:v", "libx264", "-c:a", "aac"]),
        ("g.mov", &["-c:v", "libx264", "-c:a", "aac"]),
        ("h.mp3", &["-vn"]),
        ("i.m4a", &["-vn", "-c:a", "aac"]),
        ("j.wav", &["-vn"]),
        ("k.flac", &["-vn"]),
        ("l.ogg", &["-vn", "-c:a", "libvorbis"]),
        ("m.opus", &["-vn", "-c:a", "libopus"]),
        ("n.wav", &["-vn", "-c:a", "adpcm_ms"]),
        ("o.wav", &["-vn", "-c:a", "adpcm_ima_wav"]),
        ("p.wav", &["-vn", "-c:a", "libgsm_ms", "-ar", "8000"]),
        ("q.ogg", &["-vn", "-c:a", "libspeex", "-ar", "16000"]),
    ];
    let never = AtomicBool::new(false);
    let mut tried = 0;
    for (name, args) in samples {
        // An ffmpeg without that encoder can't make the sample.
        let Some(path) = make(name, args) else { continue };
        let mut samples = 0;
        decode(&ffmpeg, &path, 0.0, None, &never, |s| {
            samples += s.len();
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{name}: {e:#}"));
        // All of it: a file that loses its start (FLV with "-ss 0") falls short.
        assert!(samples > SAMPLE_RATE * 28 / 10, "{name}: {samples} samples of 3 s");
        tried += 1;
    }
    assert!(tried >= 8, "only {tried} samples could be made");
    // NUT, a container ffmpeg reads but VODscribe doesn't take: refused.
    let nut = make("r.nut", &["-c:v", "mpeg4", "-c:a", "pcm_s16le"]).expect("ffmpeg can make NUT");
    assert!(decode(&ffmpeg, &nut, 0.0, None, &never, |_| Ok(())).is_err());
}

/// An ADPCM recording of a person's own is read, and the same file downloaded
/// from a site isn't (tools.rs `sound_decoders`: "on a person's own file
/// `OLD_RECORDERS` too"). Made with ffmpeg.
#[test]
fn a_sites_file_is_not_decoded_as_an_older_recorders() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-sites-adpcm");
    let paths = crate::Paths::new(dir.join("library"));
    let samples = |path: &Path| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut make = std::process::Command::new(&ffmpeg);
        make.args(["-v", "error", "-f", "lavfi", "-i", "sine=d=3", "-c:a", "adpcm_ms"]).arg(path);
        assert!(make.status().unwrap().success());
        let mut samples = 0;
        let read = decode(&ffmpeg, path, 0.0, None, &AtomicBool::new(false), |s| {
            samples += s.len();
            Ok(())
        });
        read.map_or(0, |()| samples)
    };
    for own in [dir.join("memo.wav"), paths.source_received(1, "wav")] {
        assert!(samples(&own) > SAMPLE_RATE * 28 / 10, "{}", own.display());
    }
    for sites in [paths.source_audio(2, "wav"), paths.source_video(2, "wav")] {
        assert_eq!(samples(&sites), 0, "{}", sites.display());
    }
}

/// From a start to an end: that second of a three-second tone and no
/// more (`audio.rs` `decode`: "from `start` seconds to `end`"). Made with
/// ffmpeg; skipped where ffmpeg isn't installed.
#[test]
fn decodes_a_stretch_only() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("decode-end");
    let path = dir.join("tone.m4a");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=3", "-c:a", "aac"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let mut samples = 0;
    decode(&ffmpeg, &path, 1.0, Some(2.0), &AtomicBool::new(false), |s| {
        samples += s.len();
        Ok(())
    })
    .unwrap();
    let secs = samples as f64 / SAMPLE_RATE as f64;
    assert!((secs - 1.0).abs() < 0.05, "{secs} s");
}

/// Audio decoded from partway in is offset by where it began (`audio.rs`
/// `Chunker::new`: "`offset` is the time of the first sample pushed").
#[test]
fn chunker_offsets_resumed_audio() {
    let mut chunker = Chunker::new(2.0, 3.0, 100.0);
    let chunks = chunker.push(&vec![0.1; 4 * SAMPLE_RATE]);
    assert_eq!(chunks[0].start, 100.0);
}

/// Chunks are cut at the quietest 20 ms frame, and between them leave
/// nothing out and nothing twice (`audio.rs` `Chunker`: "cutting at the
/// quietest 20 ms frame in that window so words are rarely split in half").
#[test]
fn chunker_cuts_at_silence_and_keeps_offsets() {
    // 1 s of tone, with silence at 2.5 s, over 6 s total.
    let mut audio: Vec<f32> = (0..6 * SAMPLE_RATE).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    let silent = (2.5 * SAMPLE_RATE as f64) as usize;
    audio[silent..silent + FRAME * 2].fill(0.0);

    let mut chunker = Chunker::new(2.0, 3.0, 0.0);
    let mut chunks = Vec::new();
    for block in audio.chunks(1000) {
        chunks.extend(chunker.push(block));
    }
    chunks.extend(chunker.finish());

    assert_eq!(chunks[0].start, 0.0);
    let first_len = chunks[0].samples.len() as f64 / SAMPLE_RATE as f64;
    assert!((first_len - 2.51).abs() < 0.02, "cut at {first_len}");
    let total: usize = chunks.iter().map(|c| c.samples.len()).sum();
    assert_eq!(total, audio.len());
    for pair in chunks.windows(2) {
        let end = pair[0].start + pair[0].samples.len() as f64 / SAMPLE_RATE as f64;
        assert!((pair[1].start - end).abs() < 1e-9);
    }
}

/// A 16 kHz mono WAV file of `parts`, each a number of seconds of one
/// 16-bit sample value, written by hand so the samples ffmpeg should give
/// back are known exactly.
fn wav(dir: &Path, name: &str, parts: &[(f64, i16)]) -> std::path::PathBuf {
    let mut data = Vec::new();
    for (secs, value) in parts {
        for _ in 0..(secs * SAMPLE_RATE as f64) as usize {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&[1, 0, 1, 0]); // PCM, mono
    file.extend_from_slice(&(SAMPLE_RATE as u32).to_le_bytes());
    file.extend_from_slice(&(SAMPLE_RATE as u32 * 2).to_le_bytes());
    file.extend_from_slice(&[2, 0, 16, 0]);
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(data.len() as u32).to_le_bytes());
    file.extend_from_slice(&data);
    let path = dir.join(name);
    std::fs::write(&path, file).unwrap();
    path
}

fn decoded(ffmpeg: &Path, input: &Path, start: f64, end: Option<f64>) -> Vec<f32> {
    let mut all = Vec::new();
    decode(ffmpeg, input, start, end, &AtomicBool::new(false), |s| {
        all.extend_from_slice(s);
        Ok(())
    })
    .unwrap_or_else(|e| panic!("{e:#}"));
    all
}

/// Samples come as numbers from -1 to 1, a 16-bit sample over 32768
/// (`audio.rs` `decode`: "Decodes any media file to 16 kHz mono").
#[test]
fn samples_are_numbers_from_minus_one_to_one() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-scale");
    let path = wav(&dir, "levels.wav", &[(0.5, 16384), (0.5, -32768)]);
    let samples = decoded(&ffmpeg, &path, 0.0, None);
    assert_eq!(samples.len(), SAMPLE_RATE);
    assert!(samples[..SAMPLE_RATE / 2].iter().all(|s| *s == 0.5));
    assert!(samples[SAMPLE_RATE / 2..].iter().all(|s| *s == -1.0));
}

/// Stereo at another rate comes out mono at 16 kHz (`audio.rs` `decode`:
/// "Decodes any media file to 16 kHz mono"). Made with ffmpeg.
#[test]
fn audio_comes_out_as_16_khz_mono() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-mono");
    let path = dir.join("stereo.wav");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=2"])
        .args(["-ac", "2"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let secs = decoded(&ffmpeg, &path, 0.0, None).len() as f64 / SAMPLE_RATE as f64;
    assert!((secs - 2.0).abs() < 0.05, "{secs} s of samples");
}

/// Resuming from a start begins there in the file, not before it
/// (`audio.rs` `decode`: "from `start` seconds"; the transcription resumes
/// where it stopped).
#[test]
fn decoding_from_a_start_leaves_what_comes_before_it_out() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-start");
    let path = wav(&dir, "two.wav", &[(1.0, 8192), (1.0, 16384)]);
    let samples = decoded(&ffmpeg, &path, 1.0, None);
    assert_eq!(samples.len(), SAMPLE_RATE);
    assert!(samples.iter().all(|s| *s == 0.5));
}

/// A stretch that ends where it starts has no audio, and isn't an error
/// (`audio.rs` `decode`: the length asked for is "`(end - start).max(0)`").
#[test]
fn a_stretch_ending_before_it_starts_decodes_nothing() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-empty");
    let path = wav(&dir, "one.wav", &[(2.0, 8192)]);
    for (start, end) in [(1.5, 1.0), (1.5, 1.5), (0.0, 0.0), (1.5, 1.5004)] {
        assert_eq!(decoded(&ffmpeg, &path, start, Some(end)).len(), 0, "{start} to {end}");
    }
}

/// A stop in the middle of decoding ends it with the stop, which is how
/// a job tells it apart from a failure (`audio.rs` `decode`: `cancel`).
#[test]
fn a_stop_ends_decoding_as_a_stop() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-stop");
    let path = wav(&dir, "one.wav", &[(2.0, 8192)]);
    let stop = AtomicBool::new(true);
    let mut heard = 0;
    let err = decode(&ffmpeg, &path, 0.0, None, &stop, |s| {
        heard += s.len();
        Ok(())
    })
    .unwrap_err();
    assert!(crate::is_canceled(&err), "{err:#}");
    assert_eq!(heard, 0, "nothing is handed on once stopped");
}

/// A reader that fails ends decoding with its error: what the worker does
/// when the transcription ahead of it has stopped (`audio.rs` `decode`:
/// `on_samples` returns a `Result`).
#[test]
fn a_reader_that_fails_ends_decoding_with_its_error() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-reader");
    let path = wav(&dir, "one.wav", &[(2.0, 8192)]);
    let mut calls = 0;
    let err = decode(&ffmpeg, &path, 0.0, None, &AtomicBool::new(false), |_| {
        calls += 1;
        anyhow::bail!("transcription stopped")
    })
    .unwrap_err();
    assert_eq!(format!("{err:#}"), "transcription stopped");
    assert_eq!(calls, 1, "not asked again after failing");
}

/// A file ffmpeg can't read fails with what ffmpeg said (`audio.rs`
/// `decode`: "ffmpeg failed: <its stderr>").
#[test]
fn a_file_ffmpeg_cannot_read_fails_with_what_it_said() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-bad");
    let path = dir.join("not-audio.mp3");
    std::fs::write(&path, b"this is text, not sound").unwrap();
    let err = decode(&ffmpeg, &path, 0.0, None, &AtomicBool::new(false), |_| Ok(())).unwrap_err();
    let said = format!("{err:#}");
    assert!(said.starts_with("ffmpeg failed: "), "{said}");
    assert!(said.len() > "ffmpeg failed: ".len(), "with ffmpeg's own words: {said}");
}

/// A file whose disk goes away partway is an error, not a file that ends
/// there, though ffmpeg exits as if it did: what's written of it is where a
/// transcription carries on from (`audio.rs` `decode`: "A file that can't be
/// read to its end (`tools::cut_off`) is an error"). A damaged file, whose
/// sound ends early for good, isn't.
#[test]
fn a_file_whose_disk_goes_away_is_not_one_that_ends_there() {
    let dir = crate::TempDir::new("audio-cut-off");
    let heard = |why: &str| {
        let said = format!("[in#0/wav @ 0x55] [error] Error during demuxing: {why}\n");
        let ffmpeg = crate::testkit::tools::fake(dir.join("ffmpeg"), move |run| {
            run.out_bytes(&[0; 2 * SAMPLE_RATE]);
            run.err(&said);
            0
        });
        let mut heard = 0;
        let ended = decode(ffmpeg.path(), &dir.join("a.mp4"), 0.0, None, &AtomicBool::new(false), |s| {
            heard += s.len();
            Ok(())
        });
        (heard, ended.err().map(|e| e.to_string()))
    };
    let (samples, error) = heard("Input/output error");
    assert_eq!(samples, SAMPLE_RATE, "what was read is given");
    assert_eq!(
        error.as_deref(),
        Some("The file couldn't be read to its end. Check the drive it's on, then try again.")
    );
    assert_eq!(heard("Invalid data found when processing input"), (SAMPLE_RATE, None));
}

/// Without ffmpeg there, decoding says it couldn't start it (`audio.rs`
/// `decode`: `.context("start ffmpeg")`).
#[test]
fn a_missing_ffmpeg_says_it_could_not_start() {
    let dir = crate::TempDir::new("audio-no-ffmpeg");
    let err =
        decode(&dir.join("no-ffmpeg"), &dir.join("a.wav"), 0.0, None, &AtomicBool::new(false), |_| Ok(())).unwrap_err();
    assert!(format!("{err:#}").starts_with("start ffmpeg"), "{err:#}");
}

/// Each chunk is between the least and the most seconds asked for, the
/// last aside, and a chunk begins where the one before ended (`audio.rs`
/// `Chunker`: "chunks of `min..=max` seconds").
#[test]
fn chunks_are_as_long_as_asked() {
    // A tone with no silence in it: the cut can fall anywhere in the window.
    let audio: Vec<f32> = (0..20 * SAMPLE_RATE).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    let mut chunker = Chunker::new(3.0, 5.0, 0.0);
    let mut chunks = chunker.push(&audio);
    chunks.extend(chunker.finish());
    assert!(chunks.len() >= 4, "{} chunks", chunks.len());
    for chunk in &chunks[..chunks.len() - 1] {
        let secs = chunk.samples.len() as f64 / SAMPLE_RATE as f64;
        assert!((3.0..=5.0).contains(&secs), "{secs} s");
    }
    assert_eq!(chunks.iter().map(|c| c.samples.len()).sum::<usize>(), audio.len());
}

/// Less than the most seconds waits to be cut: nothing comes out of the
/// stream till there's enough to choose a quiet place in, and the rest
/// comes out at its end (`audio.rs` `Chunker::push`, `finish`).
#[test]
fn audio_short_of_a_chunk_waits_for_the_end() {
    let mut chunker = Chunker::new(2.0, 3.0, 0.0);
    assert!(chunker.push(&vec![0.1; 29 * SAMPLE_RATE / 10]).is_empty());
    let last = chunker.finish().expect("what's left comes out at the end");
    assert_eq!((last.start, last.samples.len()), (0.0, 29 * SAMPLE_RATE / 10));
}

/// A fragment under a tenth of a second at the end is dropped, and one of
/// a tenth is kept (`audio.rs` `Chunker::finish`: "Fragments under 0.1 s
/// are dropped.").
#[test]
fn a_fragment_under_a_tenth_of_a_second_is_dropped() {
    let mut chunker = Chunker::new(2.0, 3.0, 0.0);
    chunker.push(&vec![0.1; SAMPLE_RATE / 10 - 1]);
    assert!(chunker.finish().is_none());
    let mut chunker = Chunker::new(2.0, 3.0, 0.0);
    chunker.push(&vec![0.1; SAMPLE_RATE / 10]);
    assert_eq!(chunker.finish().map(|c| c.samples.len()), Some(SAMPLE_RATE / 10));
}

/// A chunk after the first begins at the offset plus what came before it,
/// so a stretch resumed partway carries on in the file's own seconds
/// (`audio.rs` `Chunker::new` and `Chunk::start`: "Offset of the first
/// sample from the start of the audio, in seconds.").
#[test]
fn resumed_chunks_carry_on_in_the_files_seconds() {
    let mut chunker = Chunker::new(2.0, 3.0, 100.0);
    let chunks = chunker.push(&vec![0.1; 7 * SAMPLE_RATE]);
    assert!(chunks.len() >= 2);
    let first = chunks[0].samples.len() as f64 / SAMPLE_RATE as f64;
    assert_eq!(chunks[0].start, 100.0);
    assert!((chunks[1].start - (100.0 + first)).abs() < 1e-9, "{}", chunks[1].start);
}

/// The cut falls in the middle of the quietest 20 ms frame, not at its
/// edge: a word that ends at the frame's start isn't clipped (`audio.rs`
/// `Chunker`: "cutting at the quietest 20 ms frame in that window").
#[test]
fn a_chunk_is_cut_in_the_middle_of_the_quietest_frame() {
    let mut audio: Vec<f32> = (0..6 * SAMPLE_RATE).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    // Two seconds in and a whole number of frames on: one silent frame.
    let silent = 2 * SAMPLE_RATE + 25 * FRAME;
    audio[silent..silent + FRAME].fill(0.0);
    let chunks = Chunker::new(2.0, 3.0, 0.0).push(&audio);
    assert_eq!(chunks[0].samples.len(), silent + FRAME / 2);
}

/// `seconds` of black at 30 fps, and a beep a tenth of a second long at each
/// whole second, through ffmpeg's filter `sound`; None if it can't make it.
fn beeping(ffmpeg: &Path, path: &Path, seconds: u32, sound: &str) -> Option<()> {
    beeping_before(ffmpeg, path, seconds, sound, 0.0)
}

/// The same, its picture starting `late` seconds after its sound.
fn beeping_before(ffmpeg: &Path, path: &Path, seconds: u32, sound: &str, late: f64) -> Option<()> {
    let made = std::process::Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("color=black:s=64x36:r=30:d={seconds}")])
        .args(["-f", "lavfi", "-i"])
        .arg(format!("aevalsrc='if(lt(mod(t,1),0.1),0.5*sin(2*PI*440*t),0)':s=48000:d={seconds}"))
        .args(["-vf", &format!("trim=start={late}"), "-af", sound])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .arg(path)
        .status()
        .is_ok_and(|s| s.success());
    if !made {
        real::skipped(&format!("ffmpeg couldn't make {}", path.display()));
    }
    made.then_some(())
}

/// That each of the seconds `wanted` beeps in `path` read from `start` to
/// `end`, at its own time, and nothing else does.
fn beeps_at(ffmpeg: &Path, path: &Path, (start, end): (f64, Option<f64>), wanted: impl Iterator<Item = u32>) {
    let (mut heard, mut quiet) = (Vec::new(), SAMPLE_RATE);
    for (n, sample) in decoded(ffmpeg, path, start, end).iter().enumerate() {
        if sample.abs() < 0.06 {
            quiet += 1;
            continue;
        }
        if quiet > SAMPLE_RATE / 3 {
            heard.push(start + n as f64 / SAMPLE_RATE as f64);
        }
        quiet = 0;
    }
    let wanted: Vec<f64> = wanted.map(f64::from).filter(|t| *t >= start && end.is_none_or(|end| *t < end)).collect();
    let right = heard.len() == wanted.len() && heard.iter().zip(&wanted).all(|(h, w)| (h - w).abs() < 0.09);
    assert!(right, "{} from {start} to {end:?}: beeps at {heard:.2?}, not {wanted:?}", path.display());
}

/// Where a file has no sound, at its start (a recording whose sound starts
/// after its picture) or partway (a part of a download missing), silence is
/// read, so words and levels after it are at their own times, from the
/// start and from partway alike (`audio.rs` `decode`: "Where the file has no
/// sound (it starts late, a part is missing), silence, so each sample is in
/// its place"). Made with ffmpeg.
#[test]
fn sound_that_starts_late_or_has_a_part_missing_is_read_in_its_place() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-late");
    for name in ["late.mp4", "late.mkv", "late.ts", "gap.mp4", "gap.mkv", "gap.ts"] {
        // The first beep is missing, or the fourth.
        let late = name.starts_with("late");
        let (sound, missing) = if late { ("atrim=start=0.5", 0) } else { ("aselect='lt(t,2.9)+gte(t,3.9)'", 3) };
        let path = dir.join(name);
        if beeping(&ffmpeg, &path, 8, sound).is_none() {
            continue;
        }
        for stretch in [(0.0, None), (3.5, None), (0.0, Some(6.5))] {
            beeps_at(&ffmpeg, &path, stretch, (0..8).filter(|n| *n != missing));
        }
    }
}

/// Of a file with several sound tracks the first is read, the one the player
/// plays and a clip has, though ffmpeg would choose another: the one with
/// more channels, or marked as the default (`local::SOUND`). Made with
/// ffmpeg.
#[test]
fn the_first_of_several_sound_tracks_is_read() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-tracks");
    // The first is a tone of 440 Hz, the second one of 880.
    let hz = |path: &Path| {
        let sound = decoded(&ffmpeg, path, 0.0, None);
        let waves = sound.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        waves as f64 * SAMPLE_RATE as f64 / sound.len() as f64
    };
    for (name, second, default) in [("more-channels.mkv", "5.1", 0), ("default.mkv", "stereo", 1)] {
        let path = dir.join(name);
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=64x36:r=30:d=3"])
            .args(["-f", "lavfi", "-i", "sine=440:d=3,aformat=channel_layouts=stereo"])
            .args(["-f", "lavfi", "-i", &format!("sine=880:d=3,aformat=channel_layouts={second}")])
            .args(["-map", "0", "-map", "1", "-map", "2", "-c:v", "mpeg4", "-c:a", "ac3"])
            .args(["-disposition:a", "0", &format!("-disposition:a:{default}"), "default"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        assert!(made, "ffmpeg couldn't make {name}");
        let hz = hz(&path);
        assert!((hz - 440.0).abs() < 5.0, "{name}: {hz} Hz, the second track's");
    }
}

/// Where a file's picture starts seconds after its sound, as in a copy cut
/// out of a video, a stretch from before the picture has its sound
/// (`audio.rs` `from_the_start`: "from before its first keyframe it goes to
/// that, and the sound till then is lost"). Made with ffmpeg.
#[test]
fn sound_before_a_picture_that_starts_late_is_read() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-late-picture");
    for name in ["late.mp4", "late.mkv", "late.ts", "late.flv"] {
        let path = dir.join(name);
        // FLV has sound at 44.1 kHz.
        if beeping_before(&ffmpeg, &path, 14, "aresample=44100", 3.5).is_none() {
            continue;
        }
        for stretch in [(0.0, None), (0.5, None), (1.5, Some(6.5)), (3.4, None), (3.6, None), (10.5, None)] {
            beeps_at(&ffmpeg, &path, stretch, 0..14);
        }
    }
}

/// An MPEG-TS file is read though ffmpeg can't tell what its picture is, as
/// none of it is there, or what its sound is, which starts so late that it
/// isn't where ffmpeg looks: all the sound, in its place where there's a
/// picture to go by (`local.rs` `can_copy`: "It finds neither where the
/// stream begins far into the file, and would refuse to start on the other
/// too"). Made with ffmpeg.
#[test]
fn an_mpeg_ts_file_without_its_picture_or_much_of_its_sound_is_read() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-ts");
    let whole = dir.join("whole.ts");
    if beeping(&ffmpeg, &whole, 20, "anull").is_none() {
        return;
    }
    let whole = std::fs::read(whole).unwrap();
    let path = dir.join("no-picture.ts");
    std::fs::write(&path, damage::ts_without(&whole, |of, _| of == damage::PICTURE)).unwrap();
    beeps_at(&ffmpeg, &path, (0.0, None), 0..20);
    let path = dir.join("late-sound.ts");
    std::fs::write(&path, damage::ts_without(&whole, |of, time| of == damage::SOUND && time < 9.7)).unwrap();
    beeps_at(&ffmpeg, &path, (0.0, None), 10..20);
    // Later than ffmpeg takes for a pause ("Sound that starts more than `JUMP`
    // after the last picture seen is taken for a jump in the file's times").
    let path = dir.join("later-sound.ts");
    std::fs::write(&path, damage::ts_without(&whole, |of, time| of == damage::SOUND && time < 12.7)).unwrap();
    for stretch in [(0.0, None), (1.5, Some(16.5)), (8.0, None)] {
        beeps_at(&ffmpeg, &path, stretch, 13..20);
    }
}

/// One time that's wrong in a damaged file moves none of its sound: the
/// times after it say that nothing is missing there (`audio.rs` `BELIEVED`:
/// "in a damaged file one time alone can be wrong, by hours"), and in an
/// MPEG-TS file, whose times ffmpeg moves on after it, ffmpeg does
/// (`Sound::has_moved`). Made with ffmpeg.
#[test]
fn a_wrong_time_in_a_damaged_file_moves_none_of_its_sound() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("audio-wrong");
    type Damage = fn(&[u8], f64, f64) -> Vec<u8>;
    let kinds: [(&str, Damage); 3] = [
        ("a.flv", damage::flv_with_a_wrong_time),
        ("a.ts", damage::ts_with_a_wrong_time),
        ("b.ts", damage::ts_with_a_wrong_picture_time),
    ];
    for (name, damaged) in kinds {
        let path = dir.join(name);
        if beeping(&ffmpeg, &path, 8, "anull").is_none() {
            continue;
        }
        let whole = std::fs::read(&path).unwrap();
        for by in [1.5, 3.0, 3600.0] {
            std::fs::write(&path, damaged(&whole, 3.5, by)).unwrap();
            beeps_at(&ffmpeg, &path, (0.0, None), 0..8);
        }
    }
}

/// What `Sound` makes of `seconds` of an ffmpeg's sound, a hundred samples
/// each, that says `said`: stretches of sound (true) and silence, in
/// samples, read `most` at a time; and what else it said.
fn placed(said: &str, seconds: usize, most: usize) -> (Vec<(bool, usize)>, String) {
    let pcm = 1i16.to_le_bytes().repeat(100 * seconds);
    let mut sound = Sound::new(std::io::Cursor::new(pcm), std::io::Cursor::new(said.to_string()), 1, 100.0, most);
    let mut stretches: Vec<(bool, usize)> = Vec::new();
    while let Some(samples) = sound.read().unwrap() {
        assert!(samples.len() <= most, "{} at a time", samples.len());
        for heard in samples.into_iter().map(|s| s != 0) {
            match stretches.last_mut().filter(|(of, _)| *of == heard) {
                Some((_, long)) => *long += 1,
                None => stretches.push((heard, 1)),
            }
        }
    }
    sound.finish();
    (stretches, sound.errors())
}

/// What ffmpeg says of frames a second long, heard at `times`: each number
/// with `who` says it before it.
fn said(times: &[f64], who: &str) -> String {
    times.iter().map(|t| format!("{who}[error] {t:.6}\n{who}[fatal] 1000000.000000\n")).collect()
}

/// Silence goes where the frames' times leave room for it: before the
/// first, between two, before the last; and none where they're a few
/// hundredths off, or start again from 0 (`audio.rs` `Sound`: "with silence
/// where its file has none, so each sample is in its place"). It's the same
/// with who says them before the numbers, and however few are read at once.
#[test]
fn silence_goes_where_the_frames_times_leave_room() {
    let (sound, silence) = (|n: usize| (true, n), |n: usize| (false, n));
    for who in ["", "[Eval @ 0x7f3e876f6510] "] {
        for most in [1, 64, 100, 1000] {
            let of = |times: &[f64]| placed(&said(times, who), times.len(), most).0;
            assert_eq!(of(&[0.0, 1.0, 2.0]), [sound(300)], "{most} at a time");
            assert_eq!(of(&[0.02, 1.05, 2.0]), [sound(300)], "{most} at a time");
            assert_eq!(of(&[0.5, 1.5, 2.5]), [silence(50), sound(300)], "{most} at a time");
            assert_eq!(of(&[0.0, 1.0, 5.0, 6.0]), [sound(200), silence(300), sound(200)], "{most} at a time");
            assert_eq!(
                of(&[0.5, 1.5, 4.5, 6.0]),
                [silence(50), sound(200), silence(200), sound(100), silence(50), sound(100)],
                "{most} at a time"
            );
            assert_eq!(of(&[0.0, 1.0, 0.0, 1.0]), [sound(400)], "{most} at a time");
        }
    }
}

/// A silence is believed only once the times after it leave room for it too:
/// one that's wrong, high or low, puts none in, and what's missing for good
/// is put in whole (`audio.rs` `BELIEVED`).
#[test]
fn one_wrong_time_puts_no_silence_in() {
    let of = |times: &[f64]| placed(&said(times, ""), times.len(), 64).0;
    assert_eq!(of(&[0.0, 1.0, 9.0, 3.0, 4.0]), [(true, 500)]);
    assert_eq!(of(&[0.0, 1.0, 0.2, 3.0, 4.0]), [(true, 500)]);
    assert_eq!(of(&[0.0, 1.0, 9.0, 10.0, 11.0]), [(true, 200), (false, 700), (true, 300)]);
}

/// Sound whose times slip against its samples plays on without a break, as
/// far as they come apart (`audio.rs` `Sound::settle`: "A clock that slips
/// is followed, with nothing put in").
#[test]
fn a_clock_that_slips_puts_no_silence_in() {
    let times: Vec<f64> = (0..10).map(|n| n as f64 * 1.05).collect();
    assert_eq!(placed(&said(&times, ""), 10, 64).0, [(true, 1000)]);
}

/// Where ffmpeg says that it moved the times on, nothing is missing; after
/// that a silence is one as before (`audio.rs` `Sound::has_moved`). Its other
/// warnings are left out, and its errors told.
#[test]
fn times_ffmpeg_moved_put_no_silence_in() {
    let moved = "[aist#0:1/aac @ 0x1] [warning] timestamp discontinuity (stream id=257): -1500000, new offset= 1500000";
    // Its second line has no level of its own.
    let unknown = "[mpegts @ 0x2] [warning] Could not find codec parameters for stream 1 (Audio: aac, 0 channels)
Consider increasing the value for the 'analyzeduration' (0) and 'probesize' (5000000) options";
    let bad = "[aac @ 0x3] [error] Bad data";
    let all = format!("{unknown}\n{}{moved}\n{}{bad}\n", said(&[0.0, 1.0], ""), said(&[3.5, 4.5, 9.5, 10.5], ""));
    let (stretches, errors) = placed(&all, 6, 64);
    assert_eq!(stretches, [(true, 400), (false, 400), (true, 200)]);
    assert_eq!(errors, "[aac @ 0x3] Bad data\n");
    // Of sound at 16 kHz it says so a second and a half before.
    let half = |times: &[f64]| said(times, "").replace("1000000.0", "500000.0");
    let early =
        format!("{}{moved}\n{}", half(&[0.0, 0.5]), half(&[1.0, 1.5, 2.0, 4.0, 4.5, 5.0, 5.5, 10.0, 10.5, 11.0]));
    assert_eq!(placed(&early, 6, 64).0, [(true, 450), (false, 400), (true, 150)]);
}

/// Of a stretch without sound longer than a pause, and of a second or more
/// before the first sound, it's asked how much is a jump in the file's times,
/// by those times: what ffmpeg moved them by is taken off (`audio.rs`
/// `Sound::reading`, `Sound::jumped`). The rest is silence.
#[test]
fn only_what_is_no_jump_is_silence() {
    let asked = std::sync::Mutex::new(Vec::new());
    let of = |said: &str, seconds: usize, jump: f64| {
        let pcm = std::io::Cursor::new(1i16.to_le_bytes().repeat(100 * seconds));
        let mut sound = Sound::new(pcm, std::io::Cursor::new(said.to_string()), 1, 100.0, 64);
        sound.jumped = Some(Box::new(|from, to| {
            asked.lock().unwrap().push((from, to));
            jump
        }));
        let all: Vec<i16> = std::iter::from_fn(|| sound.read().unwrap()).flatten().collect();
        (all.iter().filter(|s| **s == 0).count(), std::mem::take(&mut *asked.lock().unwrap()))
    };
    let long = said(&[0.0, 1.0, 14.0, 15.0], "");
    assert_eq!(of(&long, 4, 0.0), (1200, vec![(2.0, 14.0)]));
    assert_eq!(of(&long, 4, 12.0), (0, vec![(2.0, 14.0)]));
    assert_eq!(of(&long, 4, 5.0), (700, vec![(2.0, 14.0)]));
    assert_eq!(of(&said(&[0.0, 1.0, 11.0, 12.0], ""), 4, 9.0), (900, vec![]), "a pause");
    assert_eq!(of(&said(&[3.0, 4.0], ""), 2, 3.0), (0, vec![(0.0, 3.0)]));
    assert_eq!(of(&said(&[0.5, 1.5], ""), 2, 0.5), (50, vec![]));
    let moved = "[aist#0:1/aac @ 0x1] [warning] timestamp discontinuity (stream id=257): -5000000, new offset= 5000000";
    let after = format!("{}{moved}\n{}", said(&[0.0, 1.0], ""), said(&[2.0, 3.0, 4.0, 17.0, 18.0], ""));
    assert_eq!(of(&after, 7, 0.0), (1200, vec![(0.0, 12.0)]));
}

/// An ffmpeg that has ended without a word on its sound's times leaves the
/// samples as they are (`audio.rs` `Sound`: "Where it says nothing that can
/// be read, the samples as they come").
#[test]
fn sound_without_times_is_left_as_it_is() {
    assert_eq!(placed("", 3, 64), (vec![(true, 300)], String::new()));
}

/// So does one that goes on running and says no more, or nothing that can be
/// read, as numbers in a terminal's colours: its word isn't waited for
/// without end (`audio.rs` `PATIENCE`).
#[test]
fn sound_whose_times_never_come_plays_on() {
    let (stderr, mut open) = std::io::pipe().unwrap();
    let coloured = b"\x1b[1;31m[error] \x1b[0m\x1b[1;31m0.000000\n\x1b[0m";
    std::io::Write::write_all(&mut open, coloured).unwrap();
    let mut sound = Sound::new(std::io::Cursor::new([1u8; 600]), stderr, 1, 100.0, 64);
    let mut samples = Vec::new();
    while let Some(more) = sound.read().unwrap() {
        samples.extend(more);
    }
    assert_eq!(samples, [0x101; 300]);
    drop(open);
}

/// A transcription is stopped though its ffmpeg says nothing of the times and
/// doesn't end (`audio.rs` `decode`: `cancel`).
#[test]
fn a_stop_ends_decoding_though_ffmpeg_says_nothing() {
    let dir = crate::TempDir::new("audio-silent");
    let gate = Gate::new();
    let held = gate.clone();
    let ffmpeg = crate::testkit::tools::fake(dir.join("ffmpeg"), move |run| {
        run.out_bytes(&[0; 2 * SAMPLE_RATE]);
        run.hold(&held) as i32
    });
    let stop = AtomicBool::new(false);
    let err = decode(ffmpeg.path(), &dir.join("a.mp4"), 0.0, None, &stop, |_| {
        gate.reached();
        stop.store(true, Ordering::Relaxed);
        Ok(())
    })
    .unwrap_err();
    assert!(crate::is_canceled(&err), "{err:#}");
}
