# Scripts

Builds, release packaging and checks, run by hand and by CI.

- `prepare-sidecars.sh`: builds the transcription workers into `apps/desktop/src-tauri/binaries/`, and fetches sherpa-onnx's libraries into `lib/`.
- `stand-in-sidecars.sh`: puts empty files in their place, enough for `cargo check` and the desktop app's tests.
- `sherpa-onnx-prebuilt.sha256`: the pinned hashes of those libraries.
- `build-profiling.sh`: builds the app with symbols and frame pointers, for profiling.
- `reset-setup.sh`: removes yt-dlp, ffmpeg, Deno and the speech models, the GPU add-on's too, so first-run setup shows again and the next transcription asks to download the speech model.
- `fetch-ffmpeg.py`: puts the ffmpeg the app ships and its ffprobe in a folder, for CI's tests.
- `third-party-notices.py`: writes `THIRD-PARTY-NOTICES.txt`; `--check` fails when it's out of date, `--page` and `--libs` when the built interface or the worker's libraries hold something it doesn't list.
- `fetch-cargo-about.sh`: downloads the pinned cargo-about for the notices.
- `check-pinned-downloads.py`: checks every pinned download is still there, at its size.
- `pins-moved.py`: whether a commit's ffmpeg or Deno is pinned to another build than this checkout's, for `build.yml`.
- `test_pins_moved.py`: its tests.
- `check-nsis-template.py`: fails when Tauri's installer template moved on from our copy.
- `check-workflows.mjs`: checks every workflow file's shape.
- `check-linux-packages.mjs`: checks `packaging/`'s files against the rest of the repository, and that the .deb and .rpm ask for nothing new.
- `check-linux-packages.test.mjs`: its tests.
- `export-demo-chat.py`: exports a VOD's chat for the website's demo, with made-up names.
- `unicode61.py`: writes the tables of how the search index's tokenizer treats each character, for the app's search terms and the website demo's; `--check` fails when they're out of date or differ.
- `release.py`: names the build's files, writes `latest.json` and the winget manifests; `--check` fails when the version and the changelog are out of step, `--version` prints the version a commit carries, `--previous` the one released before.
- `verify-release.py`: checks a release before its upload, and once published as the app and the website see it; `--signed` checks one downloaded file of it.
- `test_release.py`: tests of the two release scripts.
- `changelog-check.py`: checks the shape of `CHANGELOG.md`'s headings and unreleased entries.
- `test_changelog_check.py`: its tests.
- `test_sidecars.py`: tests of `prepare-sidecars.sh` and `stand-in-sidecars.sh`, with a stand-in for cargo.
- `citations-check.py`: refuses comments and test names that cite a private plan, the owner or code by line number, or that quote words a source file doesn't have, and counts its allow markers.
- `citations-allow.txt`: the files that check leaves out for now; to be emptied.
- `test_citations_check.py`: its tests.

## Releasing

Between releases, the root `Cargo.toml`'s version is the next one with `+dev`, such as `0.4.1+dev`, so a development build never passes for a release. It is build metadata, not `-dev`, because Linux packages can't have a hyphen in their version. Semver ranks it level with 0.4.1, so a development build isn't offered 0.4.1 by the updater.

1. Write each change's bullet in `CHANGELOG.md` as it lands, under the version's "(unreleased)" heading.
2. Freeze `main` for the release round. Until the tag only fixes land on it; features wait on their own branches.
3. When it's clean, set the version without `+dev` on `main`, date the heading, commit "Version 0.4.1" with the entry as its body, and push.
4. Once that commit is pushed and its checks pass, tag it with `git tag -s v0.4.1 -m "Version 0.4.1"` and push the tag; its run builds every system, runs every end-to-end test and publishes.
5. If that run needs a fix, revert the version commit, land the fix, then make a fresh version commit. The unpublished tag is deleted, and the new version commit gets the same tag. If the run had begun its upload, the next one refuses to replace those files. While `latest.json` doesn't name the version, clear `releases/<version>/` in R2 first. Once it does, the version is out: delete nothing there, and a fix takes the next number.
6. Once it's out, move `site` to the tag, and set `main` to `0.4.2+dev` (`Cargo.toml` and `Cargo.lock`) with an empty "0.4.2 (unreleased)" entry atop `CHANGELOG.md`; `release.py --check` keeps the two in step. Then the waiting features land.

The build signs the update bundles. The publish checks the signatures, uploads the files to R2 under `releases/<version>/` and `releases/latest/`, writes `releases/latest.json` last, then runs `verify-release.py`. The app installs an update only if it's signed with the key whose public half is in `tauri.conf.json`; back up the private key, since installed copies can't be updated without it.

The winget job then submits the version to `microsoft/winget-pkgs` as `Airodonack.VODscribe`, once `WINGET_TOKEN` is set. Set the repository variable `WINGET_SUBMIT` to `false` while a version waits in winget's review, since a newer submission starts that review over.
