# Recorded test data

- `annotations-filter-vectors.json`: keys and the filter they make, so the app and the publisher build the same filter.
- `made-as.json`: clips' files and what each was made with (none if it wasn't recorded), and the Settings › Encoding choices it needn't be made again for, so the app and the page agree.
- `rule-*.json`: the rules the core and the page each have a copy of, a table of cases each, read by both sides' tests (`shared_rule.rs`, `sharedRule.mjs`). `cases` are answered alike; `apart` are those one side gets `wrong` ("app" or "page"), its test for them ignored until it's fixed.
  - `rule-account.json`: a cast member's account.
  - `rule-card-id.json`: a streamer card's id.
  - `rule-chapter-icon.json`: a chapter's icon.
  - `rule-codec-name.json`: a clip codec's name in Settings.
  - `rule-left-out.json`: what a VODscription file may leave out.
  - `rule-limits.json`: the most a VODscription file and its chat may bring, and what's said past it.
  - `rule-point-of-view.json`: another point of view.
  - `rule-twitch-id.json`: a Twitch id, and whether it's a clip's.
- `yt-dlp-SHA2-256SUMS`, `yt-dlp-SHA2-256SUMS.sig`: a yt-dlp release's checksums and signature, for the signature check's test.
