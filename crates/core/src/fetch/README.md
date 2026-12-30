# fetch

Whether what a download left is all of the VOD, or of the section asked for, and `fetch.rs`'s tests.

- `pieces.rs`: where a whole download that comes in pieces is carried on from, and the pieces a site hasn't got.
- [`pieces`](pieces): its tests.
- `section.rs`: what's missing of a section, by what ffmpeg says as it fetches it, and when it no longer comes in.
- [`section`](section): its tests.
- `tests.rs`: the specs of `fetch.rs`: a site's details as yt-dlp gives them, a channel's page, a refused download, and the rest of its tests.
