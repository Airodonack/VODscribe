# The downloaded programs

- `renew.rs`: whether the app's own copy is the build pinned, by a small record beside it, and replacing it by that one.
- `tests.rs`: the specs of `deps.rs`: a pinned download unpacked to its program alone, a download unlike its pin or cut short refused, one that doesn't run here not installed, one replaced while it runs, kept while an older copy is in use or left aside by a kill, its progress, and a cancel.
- `tests/renew.rs`: the specs of `renew.rs`: which copies are behind their pin, and a newer one downloaded, canceled, failed, or not running here, while the one before is in use.

## Moving a pin

ffmpeg and Deno are pinned in `deps.rs`, each by its archive's address, size and SHA-256, one for each system. Everyone with the app's own copy gets the new build behind the library at the next version's first start (`renew.rs`), so a pin moves only once every test has passed with the very files pinned.

1. In `deps.rs`, change the address, size and SHA-256 for all five systems, and `label`. For ffmpeg, the Mac's ffprobe of the same build too (`MAC_FFPROBE` in `scripts/fetch-ffmpeg.py`). Leave `before_records` in `renew.rs`: it says what versions before 0.7.5 installed, not what's pinned now.
2. Check the addresses: `python3 -I scripts/check-pinned-downloads.py`.
3. Push the branch, open a pull request or start `gh workflow run build.yml --ref <branch>`, and let all of it pass. `check.yml` runs the core's specs with the ffmpeg pinned, and installs both on Linux, Windows and macOS with the app's own code (`installs_the_pinned_programs`). `build.yml` sees the pin moved (`scripts/pins-moved.py`) and runs every system's end-to-end tests, which fail without the app's own ffmpeg, the one pinned (`E2E_PINNED_FFMPEG`).
4. Deno is run only for YouTube, which CI never asks, so try it by hand: install both into a folder, and run the scenarios that reach the sites with it as the seed. The app uses its own Deno before any other JavaScript runtime, and the run's summary says `deno: the one pinned`.

   ```sh
   VODSCRIBE_TEST_BIN_DIR=<seed>/bin cargo test -p vodscribe-core --lib -- --ignored --exact deps::tests::installs_the_pinned_programs
   E2E_HOME=<an empty folder> E2E_SEED=<seed> E2E_NETWORK=1 tests/e2e/headless.sh <the app>
   ```

5. Add a line to the changelog if the new build changes something a user sees.

An end-to-end run never passes with an older tool kept from before: each run first deletes an ffmpeg or a Deno that isn't known for the build pinned (`tests/e2e/lib/ownTools.mjs`), and setup downloads it. A release can't be published without all this either: a tag's run is the full one, of that very commit.
