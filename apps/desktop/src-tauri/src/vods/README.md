# The library commands' tests

- `tests.rs`: the files in `tests/` that hold the specs of `vods.rs`, and what they share: a transcription asked for and seen through the commands, and the lock-order check.
- `tests/adding.rs`: adding VODs, and refreshing their details.
- `tests/list.rs`: listing and ordering VODs.
- `tests/dragging.rs`: rows of the library, or the VOD in the player, dragged out of the window as their files, and what of a VOD's video stays with the app that took it.
- `tests/removing.rs`: removing VODs, which ends their transcription and chat download, erasing them, and deleting their videos.
- `tests/transcribing.rs`: asking for a VOD's transcription, or for what an edit plays.
- `tests/sharing_the_video.rs`: Play and transcribing all of a VOD from a site without its own player, which download the same file, one waiting for the other.
- `tests/their_files.rs`: the user's own files in the kept videos' folder, which nothing that deletes a video, and no download, takes for a VOD's.
- `tests/reading.rs`: reading a VOD's transcript and captions, the names `from:` suggests, showing and opening its file, and playing a Twitch clip or a Kick VOD.
