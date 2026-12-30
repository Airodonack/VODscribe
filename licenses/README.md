# Licenses

What `scripts/third-party-notices.py` makes `apps/desktop/src-tauri/THIRD-PARTY-NOTICES.txt` from.

- `about.toml`: the licences the Rust dependencies may use; any other fails the notices, and with them CI.
- `about.hbs`: cargo-about's template for the Rust dependencies' part of the notices.
- `libraries/`: the licences of what is built in without being a crate or an installed package, each copied from its own source at the version the script names.

## A new sherpa-onnx

The script lists what one release's libraries hold, and refuses another until its list is gone through:

1. Run it with `--libs` on the new libraries (`target/sherpa-onnx-prebuilt`, once `scripts/prepare-sidecars.sh` has run). It names a part that isn't listed.
2. Take the versions from `cmake/` at the new tag, and from `cmake/` of kaldi-decoder and kaldi-native-fbank at the versions it names. A part that is only headers, such as Eigen, shows there and not in `--libs`.
3. Copy each licence again from its source at that version. ONNX Runtime's `ThirdPartyNotices.txt` covers what is inside it.
4. Set `SHERPA_ONNX` and write the notices.

## A new Rust

The script does the same for the standard library: compare `library/Cargo.lock` at the new version's tag of rust-lang/rust with `PROGRAMS`, copy the licences of what's new, set `RUST` and write the notices.
