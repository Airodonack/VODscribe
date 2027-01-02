//! Transcription runs in its own process so a GPU crash or out-of-memory
//! error only fails that one job, and so the GPU build can link the CUDA
//! libraries without the app depending on them.
//!
//! Usage: vodscribe-worker --model <dir> --provider cpu|cuda --ffmpeg <path>
//!                         [--batch <chunks per decode>] [--start <secs>] [--end <secs>]
//!                         [--exit-on-stdin-close] [--own-file] <audio>
//!
//! Prints JSON lines to stdout: `{"ready":true}` once the model has loaded,
//! then `{"end":<secs>,"words":[...]}` per batch of audio. Exits non-zero on
//! error: with `pipeline::AUDIO_FAILED` when the audio couldn't be read, else 1.
//!
//! With --exit-on-stdin-close (the app's way), stdin is a pipe from the app,
//! which never writes to it: when it closes, the app is gone (quit, crashed or
//! killed) and the worker stops at once.
//!
//! --own-file says that the audio is a person's own file, not what a site sent:
//! ffmpeg may then decode older recorders' sound too (`tools::sound_decoders`).

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use serde_json::json;
use vodscribe_core::asr::{Parallelism, Provider, Transcriber};
use vodscribe_core::audio::{self, Chunk, Chunker};

const CHUNK_MIN_SECS: f64 = 20.0;
const CHUNK_MAX_SECS: f64 = 30.0;

struct Args {
    model: PathBuf,
    provider: Provider,
    ffmpeg: PathBuf,
    audio: PathBuf,
    /// Resume point, in seconds.
    start: f64,
    /// Where to stop, in seconds; None: the end of the audio.
    end: Option<f64>,
    batch: usize,
    exit_on_stdin_close: bool,
    own_file: bool,
}

fn parse_args() -> Result<Args> {
    let mut args = std::env::args().skip(1);
    let (mut model, mut provider, mut ffmpeg, mut audio, mut start, mut end, mut batch) =
        (None, Provider::Cpu, None, None, 0.0, None, 1);
    let (mut exit_on_stdin_close, mut own_file) = (false, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--model" => model = args.next().map(PathBuf::from),
            "--ffmpeg" => ffmpeg = args.next().map(PathBuf::from),
            "--start" => start = args.next().context("--start needs a value")?.parse().context("--start")?,
            "--end" => end = Some(args.next().context("--end needs a value")?.parse().context("--end")?),
            "--batch" => batch = args.next().context("--batch needs a value")?.parse().context("--batch")?,
            "--exit-on-stdin-close" => exit_on_stdin_close = true,
            "--own-file" => own_file = true,
            "--provider" => {
                provider = match args.next().as_deref() {
                    Some("cpu") => Provider::Cpu,
                    Some("cuda") => Provider::Cuda,
                    other => bail!("unknown provider {other:?}"),
                }
            }
            _ if audio.is_none() && !a.starts_with("--") => audio = Some(PathBuf::from(a)),
            _ => bail!("unexpected argument {a}"),
        }
    }
    Ok(Args {
        model: model.context("--model is required")?,
        provider,
        ffmpeg: ffmpeg.context("--ffmpeg is required")?,
        audio: audio.context("an audio file is required")?,
        start,
        end,
        batch,
        exit_on_stdin_close,
        own_file,
    })
}

fn emit(value: serde_json::Value) -> Result<()> {
    // A closed stdout means the app went away; the error ends the process.
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()?;
    Ok(())
}

/// On Windows the GPU worker imports onnxruntime.dll by name, and Windows
/// searches System32 before PATH, where Windows 11 keeps an old copy of its
/// own. That copy has no CUDA provider, so the model would quietly run on the
/// CPU under a "graphics card" note. Fails instead, so the app falls back to
/// the CPU worker and says so.
#[cfg(windows)]
fn check_onnxruntime_is_the_pack_copy() -> Result<()> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetModuleFileNameW(module: *mut std::ffi::c_void, out: *mut u16, len: u32) -> u32;
    }
    let name: Vec<u16> = "onnxruntime.dll".encode_utf16().chain([0]).collect();
    let mut buf = vec![0u16; 32768];
    // SAFETY: a NUL-terminated name and a buffer of the length passed.
    let len = unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return Ok(());
        }
        GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32)
    };
    let path = std::ffi::OsString::from_wide(&buf[..len as usize]).to_string_lossy().to_lowercase();
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase();
    if path.starts_with(&windows) {
        anyhow::bail!("Windows' own ONNX Runtime ({path}) was loaded instead of the GPU add-on's");
    }
    Ok(())
}

/// Transcribes what it's asked. The error within is the audio's, which
/// another device would fail on too.
fn run() -> Result<Result<()>> {
    let args = parse_args()?;
    // Stopped any other way than by its own quit (a crash, a kill), the app
    // can't stop its worker, which would otherwise run on till its next
    // batch's words found no one to read them (a minute or more on a slow
    // computer), and its ffmpeg after it.
    if args.exit_on_stdin_close {
        vodscribe_core::tools::exit_when_stdin_closes();
    }
    if args.own_file {
        vodscribe_core::tools::is_own(&args.audio);
    }
    #[cfg(windows)]
    if args.provider == Provider::Cuda {
        check_onnxruntime_is_the_pack_copy()?;
    }
    let parallelism = match args.provider {
        Provider::Cpu => Parallelism { batch: args.batch, ..Parallelism::auto() },
        // One decode at a time keeps the GPU busy; extra CPU threads only feed it.
        Provider::Cuda => Parallelism { workers: 1, threads: 2, batch: args.batch },
    };
    let transcriber = Transcriber::load(&args.model, args.provider, parallelism)?;
    emit(json!({ "ready": true }))?;

    // The audio is decoded and cut into chunks on a thread of its own, a few
    // chunks ahead of the transcription, so neither waits for the other.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Chunk>(transcriber.queue_size());
    let (ffmpeg, audio, start, end) = (args.ffmpeg.clone(), args.audio.clone(), args.start, args.end);
    let decoder = std::thread::spawn(move || -> Result<()> {
        let never = AtomicBool::new(false);
        let mut chunker = Chunker::new(CHUNK_MIN_SECS, CHUNK_MAX_SECS, start);
        // A send fails only once the transcription has stopped, which has its own error.
        audio::decode(&ffmpeg, &audio, start, end, &never, |samples| {
            for chunk in chunker.push(samples) {
                tx.send(chunk).map_err(|_| anyhow::anyhow!("transcription stopped"))?;
            }
            Ok(())
        })?;
        if let Some(chunk) = chunker.finish() {
            tx.send(chunk).map_err(|_| anyhow::anyhow!("transcription stopped"))?;
        }
        Ok(())
    });
    transcriber.transcribe_stream(rx, |end, words| emit(json!({ "end": end, "words": words })))?;
    Ok(decoder.join().unwrap_or_else(|_| Err(anyhow::anyhow!("decoding the audio crashed"))))
}

fn main() {
    let (error, code) = match run() {
        Ok(Ok(())) => return,
        Ok(Err(audio)) => (audio, vodscribe_core::pipeline::AUDIO_FAILED),
        Err(e) => (e, 1),
    };
    eprintln!("error: {error:#}");
    std::process::exit(code);
}
