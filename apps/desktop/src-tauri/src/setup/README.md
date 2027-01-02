# Setup's tests

- `tests.rs`: the files in `tests/` that hold the specs of `setup.rs`, and what they share: the downloads' hosts faked, a computer's own programs, an install's events heard, and the speech models as an install leaves them.
- `tests/first_run.rs`: what setup says the computer has, setup's run and its cancel, and yt-dlp's update.
- `tests/deno.rs`: Deno's download behind the library: as a job, canceled, stopped by Repair, and where setup never shows.
- `tests/newer_tools.rs`: the specs of `newer_tools.rs`: a newer ffmpeg and Deno than the ones here, downloaded behind the library as jobs, canceled, and stopped by Repair.
- `tests/gpu_add_on.rs`: the GPU add-on: what it says, its install, its cancel and its removal.
- `tests/settings.rs`: the settings commands: reading, saving and resetting them, a file that can't be read, and the formats the ffmpeg in use can't make.
- `tests/storage.rs`: the downloads' size and Repair, the kept videos' size, the library's copy from before 0.7.5, the data folder, and what this computer plays.
