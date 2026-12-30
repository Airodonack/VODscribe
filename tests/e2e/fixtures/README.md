# Test fixtures

Recorded files the scenarios use, and the scripts that made them. Videos are made at test time by `lib/fixtures.mjs`, so none are kept here.

- `eagle-has-landed.mp3`: Apollo 11's landing, 5 seconds, "Houston, Tranquility Base here. The Eagle has landed."; NASA, public domain, from [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Apollo_11_Eagle_Has_Landed.mp3).
- `library-0.3.0.sqlite`, `settings-0.3.0.json`: the landing transcribed and the dark theme, as 0.3.0 left them, for `upgrade`.
- `library-0.5.0.sqlite`, `settings-0.5.0.json`: the same as 0.5.0 left them, with ten minutes of the landing paused part-way, for `upgrade-0.5.0`.
- `library-0.4.0.sqlite`, `library-0.5.1.sqlite`, `library-0.5.2-dev.sqlite` and their `settings-<version>.json`: the upgrade matrix, every kind of row each release kept.
- `library-0.7.3.sqlite`, `settings-0.7.3.json`, `layers-0.7.3.json`, `shown-0.7.3.json`: a library of everything 0.7.3 keeps, its settings, its timeline's layers, and what 0.7.3 itself showed of them, for `upgrade-0.7.3`.
- The libraries and settings files are core's test fixtures too (`testkit::Released`).
- `annotations-minute.json`, `annotations-minute.chat.json`: a made-up VODscription and chat for a minute-long VOD, for `annotations`.
- `streamer-cards.json`: made-up streamer cards and their index, for `streamer-card`.
- `make-old-library.mjs`: makes an old release's library by driving that release.
- `make-matrix-library.mjs`: makes a matrix library from that release's own migrations.
- `make-0.7.3-library.mjs`: makes 0.7.3's by driving 0.7.3 from its release: it opens 0.5.2-dev's, then adds what came since.
- `shown.mjs`: everything a version shows of its library and settings, as plain rows, so two versions can be compared.
- `upgrade-matrix.mjs`: the checks every `upgrade-<version>` scenario shares.
- `large-library.mjs`: grows a library to 60 VODs of two hours' talk, for `search-large` and `perf-library`.

The libraries keep folders as placeholders (`{FIXTURES}` this one, `{SPEECH}` and `{MADE}` the files made at test time, `{DATA}` the app's own), and the annotations their platform and id as `{PLATFORM}` and `{ID}`; the scenarios fill them in. When a release changes the library's format or the settings, make its library by driving that release: a script as `make-0.7.3-library.mjs`, which opens the last one's library and adds what's new, with its scenario file. (`make-matrix-library.mjs` can't: it runs only the migrations that are plain SQL.)
