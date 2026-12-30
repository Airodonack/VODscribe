# The transcription queue's tests

- `tests.rs`: the specs of `worker.rs`: its two stages, one request each at a time in the order asked, what survives a quit, how a request ends and what goes with it, the waveform read as the audio comes, which worker transcribes, and that a program that hangs holds up no pause.
