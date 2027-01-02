# The speech model's tests

- `tests.rs`: the specs of `speech_model.rs`: nothing downloaded till a transcription asks, and what the page asks then; the model's download as a job, listed with its progress, Cancel and Try again; carried on from its bytes after a quit, a lost connection, a failure or a Repair that couldn't; not begun again unasked after a full disk or a file that doesn't match; the transcriptions asked meanwhile, which wait for it, and are paused when it's canceled.
- `tests/card.rs`: the same with a graphics card: offered, its add-on downloaded and waited for; a transcription the card doesn't take paused with why, tried again or done with the processor.
