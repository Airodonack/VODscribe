"""Writes apps/desktop/src-tauri/THIRD-PARTY-NOTICES.txt: the licenses of
everything compiled into VODscribe. The installers include it, and
vodscribe.com/third-party-notices.txt serves it.

    python3 scripts/third-party-notices.py [--check]
    python3 scripts/third-party-notices.py --page <dir>
    python3 scripts/third-party-notices.py --libs <dir>

Needs cargo-about 0.9 (`cargo install cargo-about --locked`, or $CARGO_ABOUT)
and `pnpm install`. Rust crates come from cargo-about, which also refuses any
license not accepted in licenses/about.toml. The rest is listed here: the
JavaScript packages in the app's interface, and the libraries linked into the
worker and the app, whose licenses are in licenses/libraries.

--check fails if the file is out of date, so CI catches a dependency change
that wasn't regenerated. The other two compare the lists here with what was
built. --page reads the source maps of a built interface (`pnpm --filter
desktop exec vite build --sourcemap`, then apps/desktop/build). --libs reads
sherpa-onnx's libraries, where scripts/prepare-sidecars.sh unpacked them.
Neither needs cargo-about.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import NamedTuple

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "apps/desktop/src-tauri/THIRD-PARTY-NOTICES.txt"
LIBRARIES = ROOT / "licenses/libraries"
RULE = "-" * 78

# The packages in the app's JavaScript. --page finds one that's missing.
JS_PACKAGES = [
    "@sveltejs/kit",
    "@tauri-apps/api",
    "@tauri-apps/plugin-clipboard-manager",
    "@tauri-apps/plugin-dialog",
    "@tauri-apps/plugin-opener",
    "@tauri-apps/plugin-process",
    "@tauri-apps/plugin-updater",
    "clsx",
    "devalue",
    "hls.js",
    "svelte",
]
LICENSE_FILES = ["LICENSE", "LICENSE.md", "license", "LICENSE-MIT", "LICENSE.txt"]


class Part(NamedTuple):
    """Something built into a package or library, with its license's file in
    licenses/libraries."""

    name: str
    license: str
    file: str
    source: str = ""


# The packages already inside another one's published file, by that package.
# Their versions are in its devDependencies.
BUNDLED = {
    "hls.js": [
        Part("@svta/cml-cmcd", "Apache-2.0", "svta-cml-cmcd-LICENSE"),
        Part("@svta/cml-id3", "Apache-2.0", "svta-cml-LICENSE"),
        Part("@svta/cml-structured-field-values", "Apache-2.0", "svta-cml-LICENSE"),
        Part("eventemitter3", "MIT", "eventemitter3-LICENSE"),
        Part("url-toolkit", "Apache-2.0", "url-toolkit-LICENSE"),
    ]
}

# The sherpa-onnx release WORKER was read from. sherpa-onnx itself is among
# the Rust crates.
SHERPA_ONNX = "1.13.8"
# What its libraries hold. The names are from the libraries, by --libs and
# their symbols; the versions from the cmake files of sherpa-onnx, kaldi-decoder
# and kaldi-native-fbank.
WORKER = [
    Part("Eigen 5.0.1", "MPL-2.0", "eigen-COPYING.MPL2", "https://gitlab.com/libeigen/eigen"),
    Part("hclust-cpp 2026-02-25", "BSD-2-Clause", "hclust-cpp-LICENSE", "https://github.com/csukuangfj/hclust-cpp"),
    Part("kaldi-decoder 0.3.0", "Apache-2.0", "kaldi-decoder-LICENSE", "https://github.com/k2-fsa/kaldi-decoder"),
    Part("kaldi-native-fbank 1.22.3", "Apache-2.0", "kaldi-native-fbank-LICENSE", "https://github.com/csukuangfj/kaldi-native-fbank"),
    Part("kaldifst 1.8.0", "Apache-2.0", "kaldifst-LICENSE", "https://github.com/k2-fsa/kaldifst"),
    Part("KISS FFT febd4cae", "BSD-3-Clause", "kissfft-COPYING", "https://github.com/mborgerding/kissfft"),
    Part("JSON for Modern C++ 3.12.0", "MIT", "nlohmann-json-LICENSE.MIT", "https://github.com/nlohmann/json"),
    Part("OpenFst 1.8.5", "Apache-2.0", "openfst-COPYING", "https://github.com/csukuangfj/openfst"),
    Part("simple-sentencepiece 0.7", "Apache-2.0", "simple-sentencepiece-LICENSE", "https://github.com/pkufool/simple-sentencepiece"),
    Part("Darts-clone, in simple-sentencepiece", "BSD-2-Clause", "darts-clone-LICENSE", "https://github.com/s-yata/darts-clone"),
    Part("ThreadPool, in simple-sentencepiece", "Zlib", "ThreadPool-LICENSE", "https://github.com/progschj/ThreadPool"),
    Part("ONNX Runtime 1.28.2", "MIT", "onnxruntime-LICENSE", "https://github.com/microsoft/onnxruntime"),
    Part(
        "What ONNX Runtime includes, with some that only its other builds do",
        "Microsoft's list",
        "onnxruntime-ThirdPartyNotices.txt",
    ),
]
# The part of WORKER each library is, by its file's name, and each source
# folder of its build (_deps/<name>-src), which its messages name. onnx to
# microsoft_wil are in ONNX Runtime's own list.
IN_WORKER = {
    "sherpa-onnx-c-api": "sherpa-onnx",
    "sherpa-onnx-core": "sherpa-onnx",
    "kaldi-decoder-core": "kaldi-decoder",
    "kaldi_decoder": "kaldi-decoder",
    "sherpa-onnx-kaldifst-core": "kaldifst",
    "kaldifst": "kaldifst",
    "sherpa-onnx-fstfar": "OpenFst",
    "sherpa-onnx-fst": "OpenFst",
    "openfst": "OpenFst",
    "kaldi-native-fbank-core": "kaldi-native-fbank",
    "kaldi_native_fbank": "kaldi-native-fbank",
    "kissfft-float": "KISS FFT",
    "kissfft": "KISS FFT",
    "ssentencepiece_core": "simple-sentencepiece",
    "simple-sentencepiece": "simple-sentencepiece",
    "onnxruntime": "ONNX Runtime",
    "onnx": "ONNX Runtime",
    "abseil_cpp": "ONNX Runtime",
    "protobuf": "ONNX Runtime",
    "re2": "ONNX Runtime",
    "pytorch_cpuinfo": "ONNX Runtime",
    "microsoft_wil": "ONNX Runtime",
}

# The Rust release whose standard library PROGRAMS lists.
RUST = "1.99.0"
# What the Rust programs hold that isn't a crate of theirs: the standard
# library, with the crates of its own library/Cargo.lock that it's built with on
# our systems and that aren't among ours too; and WebView2's loader, which comes
# built in the crate webview2-com-sys, without its license.
PROGRAMS = [
    Part("The Rust standard library", "MIT OR Apache-2.0", "rust-LICENSE-MIT", "https://github.com/rust-lang/rust"),
    Part(
        "compiler-builtins, in the standard library",
        "MIT AND Apache-2.0 WITH LLVM-exception",
        "compiler-builtins-LICENSE.txt",
        "https://github.com/rust-lang/compiler-builtins",
    ),
    Part("addr2line 0.27.1, in the standard library", "Apache-2.0 OR MIT", "addr2line-LICENSE-MIT", "https://crates.io/crates/addr2line"),
    Part("gimli 0.34.0, in the standard library", "MIT OR Apache-2.0", "gimli-LICENSE-MIT", "https://crates.io/crates/gimli"),
    Part("object 0.39.1, in the standard library", "Apache-2.0 OR MIT", "object-LICENSE-MIT", "https://crates.io/crates/object"),
    Part("rustc-demangle 0.1.28, in the standard library", "MIT OR Apache-2.0", "rustc-demangle-LICENSE-MIT", "https://crates.io/crates/rustc-demangle"),
    Part(
        "Microsoft Edge WebView2 loader, in the Windows app",
        "BSD-3-Clause",
        "webview2-LICENSE.txt",
        "https://www.nuget.org/packages/Microsoft.Web.WebView2",
    ),
]


def package_dir(name: str) -> Path:
    """The copy of `name` the app's build uses, found as Node finds it: in
    apps/desktop/node_modules, or for an indirect dependency, beside a package
    that depends on it (pnpm puts a package's dependencies next to it)."""
    direct = ROOT / "apps/desktop/node_modules" / name
    if direct.is_dir():
        return direct.resolve()
    for other in JS_PACKAGES:
        d = ROOT / "apps/desktop/node_modules" / other
        if d.is_dir():
            # .../node_modules/<other>, scoped or not, then its sibling `name`.
            store = d.resolve().parents[other.count("/")]
            if (store / name / "package.json").is_file():
                return store / name
    sys.exit(f"{name} isn't installed for apps/desktop; run pnpm install")


def js_section() -> str:
    # Every runtime dependency of the app ends up in its JavaScript, so each
    # must be listed (with whatever else the bundle pulls in, like svelte).
    deps = json.loads((ROOT / "apps/desktop/package.json").read_text()).get("dependencies", {})
    missing = sorted(set(deps) - set(JS_PACKAGES))
    if missing:
        sys.exit(f"add {', '.join(missing)} to JS_PACKAGES in scripts/third-party-notices.py")
    parts = ["\nJavaScript packages in the app's interface\n"]
    tauri_mit = (package_dir("@tauri-apps/api") / "LICENSE-MIT").read_text()
    for name in JS_PACKAGES:
        d = package_dir(name)
        meta = json.loads((d / "package.json").read_text())
        text = next(((d / f).read_text() for f in LICENSE_FILES if (d / f).is_file()), None)
        if text is None and name.startswith("@tauri-apps/"):
            # Tauri's plugins ship only an SPDX tag; they're under Tauri's MIT license.
            text = tauri_mit
        if text is None:
            sys.exit(f"no license text found for {name}")
        parts.append(f"{RULE}\n{name} {meta['version']} ({meta.get('license', '')})\n\n{text.strip()}\n")
        inside, built_with = BUNDLED.get(name, []), meta.get("devDependencies", {})
        if gone := [p.name for p in inside if p.name not in built_with]:
            sys.exit(f"{name} {meta['version']} isn't built with {', '.join(gone)} any more: see BUNDLED in scripts/third-party-notices.py")
        parts.extend(entries([p._replace(name=f"{p.name} {built_with[p.name]}, in {name}") for p in inside]))
    return "\n".join(parts)


def entries(parts: list[Part]) -> list[str]:
    """Each license's text once, under the parts that have it word for word."""
    by_text: dict[str, list[Part]] = {}
    for part in parts:
        text = (LIBRARIES / part.file).read_text(encoding="utf-8").strip("\n")
        by_text.setdefault(text, []).append(part)
    out = []
    for text, having in by_text.items():
        names = "\n".join(f"{p.name} ({p.license}){' ' + p.source if p.source else ''}" for p in having)
        out.append(f"{RULE}\n{names}\n\n{text}\n")
    return out


def libraries_section() -> str:
    pinned = set(re.findall(r"sherpa-onnx-v([\d.]+)-", (ROOT / "scripts/sherpa-onnx-prebuilt.sha256").read_text()))
    if pinned != {SHERPA_ONNX}:
        sys.exit(
            f"WORKER in scripts/third-party-notices.py lists what sherpa-onnx {SHERPA_ONNX} holds, and the worker "
            f"links {', '.join(sorted(pinned))}: go through it as licenses/README.md says"
        )
    toolchain = re.search(r'^channel = "([^"]+)"', (ROOT / "rust-toolchain.toml").read_text(), re.M)
    if not toolchain or toolchain[1] != RUST:
        sys.exit(
            f"PROGRAMS in scripts/third-party-notices.py lists Rust {RUST}'s standard library, and "
            "rust-toolchain.toml has another: go through it as licenses/README.md says"
        )
    worker = ["\nLinked into the transcription worker, in sherpa-onnx's libraries\n", *entries(WORKER)]
    return "\n".join([*worker, "\nIn the app and the worker\n", *entries(PROGRAMS)])


def check_page(folder: Path) -> None:
    """Every package the interface's source maps name is listed. A package may
    be bundled already, so its own source map is read too."""
    listed = set(JS_PACKAGES) | {p.name for parts in BUNDLED.values() for p in parts}
    maps = [json.loads(m.read_text(encoding="utf-8")) for m in sorted(folder.rglob("*.js.map"))]
    if not maps:
        sys.exit(f"no source maps in {folder}: build with --sourcemap")

    def modules(source_map: dict) -> set[tuple[str, str]]:
        inside = [s.rsplit("node_modules/", 1)[1] for s in source_map["sources"] if s and "node_modules/" in s]
        return {re.fullmatch(r"((?:@[^/]+/)?[^/]+)/(.*)", s).groups() for s in inside}

    found = set().union(*map(modules, maps))
    names = {name for name, _ in found}
    for name, file in found:
        if name in JS_PACKAGES and (own := package_dir(name) / f"{file}.map").is_file():
            names |= {inner for inner, _ in modules(json.loads(own.read_text(encoding="utf-8")))}
    if missing := sorted(names - listed):
        sys.exit(f"in the app's JavaScript but not in scripts/third-party-notices.py: {', '.join(missing)}")
    print(f"the {len(names)} packages in the app's JavaScript are all listed")


def check_libs(folder: Path) -> None:
    """Every library the worker links, and every source folder one names, is
    in IN_WORKER, and what that says is listed."""
    build = (ROOT / "third_party/sherpa-onnx-sys/build.rs").read_text(encoding="utf-8")
    block = re.search(r"SHERPA_ONNX_STATIC_LIBS[^=]*=\s*&\[(.*?)\]", build, re.S)
    linked = set(re.findall(r'"([^"]+)"', block[1])) if block else set()
    files = [
        f
        for f in sorted(folder.rglob("*"))
        if f.suffix in (".a", ".lib", ".so", ".dll") and f.is_file() and f.stem.removeprefix("lib") in linked
    ]
    if not files:
        sys.exit(f"none of the libraries third_party/sherpa-onnx-sys links are in {folder}")
    names = {f.stem.removeprefix("lib") for f in files}
    for f in files:
        names |= {n.decode() for n in re.findall(rb"_deps[/\\]([\w.-]+?)-(?:src|build)\b", f.read_bytes())}
    listed = ["sherpa-onnx", *(p.name for p in WORKER)]
    missing = sorted(n for n in names if not any(p.startswith(IN_WORKER.get(n, "\0")) for p in listed))
    if missing:
        sys.exit(f"in the worker's libraries but not in scripts/third-party-notices.py: {', '.join(missing)}")
    print(f"the {len(names)} parts named in {len(files)} libraries are all listed")


def rust_section() -> str:
    # --fail: without it a crate with no license at all is only a warning, and
    # is left out. Its messages, which name the crate, go to the terminal.
    command = [os.environ.get("CARGO_ABOUT", "cargo-about"), "generate", "--fail"]
    command += ["--config", "licenses/about.toml", "licenses/about.hbs"]
    run = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
    if run.returncode:
        sys.exit("cargo-about refused a license, or couldn't read one: see above")
    return run.stdout


def main() -> None:
    args = sys.argv[1:]
    if len(args) == 2 and args[0] in ("--page", "--libs"):
        return (check_page if args[0] == "--page" else check_libs)(Path(args[1]))
    if args not in ([], ["--check"]):
        sys.exit(__doc__)
    notices = rust_section().rstrip() + "\n" + js_section() + libraries_section()
    if args:
        if not OUT.is_file() or OUT.read_text(encoding="utf-8") != notices:
            sys.exit(f"{OUT.relative_to(ROOT)} is out of date: run python3 scripts/third-party-notices.py")
        return
    OUT.write_text(notices, encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)} ({len(notices):,} bytes)")


if __name__ == "__main__":
    main()
