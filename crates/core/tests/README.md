# vodscribe-core test cases

- `gaps.rs`: clips and edits of files whose picture or sound starts late, ends early or stops for a while are in step and as long as asked.
- `mpeg_ts.rs`: clips and edits made from `.ts` files have their picture and sound from the moment asked, and transcriptions each sound in its place.
- `open_gop.rs`: thumbnails, clips and edits from just before a keyframe, in a file with open GOPs, have the frames asked for.
- `phrase-search.json`: phrase search cases, run by `db.rs`'s tests and by the website's port of the search.
- `race_settle_mid_session.rs`: a connection opened mid-session moves no file a job has.
- `sections.rs`: thumbnails, clips and edits made from a downloaded section of a VOD, or one kept of its deleted video, show the frames asked for.
- `system_ffmpeg.rs`: a format the system's ffmpeg can't make is said to be the system's.
- [`data`](data): recorded files the unit tests read.
