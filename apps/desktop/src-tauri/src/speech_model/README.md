# The speech model's tests

- `tests.rs`: the specs of `speech_model.rs`: the model's download as a job, listed with its progress, Cancel and Try again; carried on from its bytes after a quit, a lost connection, a failure or a Repair that couldn't; not begun again unasked after a full disk or a file that doesn't match; the transcriptions asked meanwhile, which wait for it, and are paused when it's canceled.
