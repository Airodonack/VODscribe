// Runs the end-to-end tests on Linux distributions, each in a container:
// our package installed with the distribution's own package manager (so its
// dependencies resolve from that distribution), then the suite, headless
// (Xvfb, with openbox as the window manager), through WebDriver.
//
//   node tests/e2e/distros.mjs <folder with the .deb and .rpm> [--only a,b] [-- run.mjs options]
//
// Arch-based ones get no package of ours yet: the .deb's files are unpacked
// over Arch's own libraries, as an AUR package built from it would, to see
// what such users would meet.
//
// By default, under X11 (Xvfb with openbox) in the light scheme: that the
// app installs, starts and works on each one's libraries. The options run
// it in other display environments, for how it behaves there (both of the
// embedded player's bugs seen on a desktop hid from the default):
//
//   --env weston|gnome   headless weston, or headless GNOME Shell (its own
//                        D-Bus and settings; its screenshots allowed by a
//                        test extension, gnome-shell/), Wayland both
//   --scheme dark        the dark colour scheme (GTK's theme, GNOME's setting)
//   --gpu nvidia         the host's NVIDIA GPU in the container (podman's
//                        CDI device), drawing with NVIDIA's own libraries
//   --gpu dri            the host's render nodes (/dev/dri/renderD*) in the
//                        container, drawing with the distribution's Mesa
//                        (Intel and AMD GPUs; on a GPU Mesa has no driver
//                        for, its software fallback)
//   --profile            each scenario sampled by perf (run.mjs --profile),
//                        into <the cell's results>/perf; perf installed in
//                        the cell (Debian, Fedora and Arch: Ubuntu's perf
//                        must match the host's kernel). The packaged app has
//                        no symbols of ours: for our own code, profile the
//                        profiling build instead (README, "Profiling").
//   --parallel N         N apps at once in the cell (run.mjs --parallel),
//                        for a host with the cores and memory (default 1)
//
// Portals, real desktops and window managers' own ways aren't here: that's
// the runners' (runners.mjs).
//
// Behaviour on a few distributions, every environment, e.g.:
//   node tests/e2e/distros.mjs pkgs --only debian-13,arch --env gnome --scheme dark -- --only site-embed
//
// Environment:
//   E2E_PODMAN   the podman command (default "podman"; a wrapper for another store)
//   E2E_NODE     the Node folder (with bin/node) mounted into each container
//                (default: the one running this). It has to run on each
//                distribution, as nodejs.org's builds do and a
//                distribution's own package may not
//   TAURI_DRIVER the tauri-driver mounted beside it (default: PATH's)
//   E2E_SEED     a data folder with bin/ and models/ to start each run with
//                (default: none, so first-run setup downloads them)
//   E2E_WORK     scratch space: each run's data folder (default tests/e2e/out/distros)
// The rest of run.mjs's own (E2E_NETWORK, E2E_TRACE, PROFILE_CG, ...) are
// passed on to each cell as they're set here.
// Results: tests/e2e/out/distros/<name>/ (results.json, run.log, screenshots;
// install.log, what the package manager said). Every distribution runs; the
// exit code says if one failed: a scenario, or its package didn't install.

import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.join(here, "..", "..");

/**
 * Every environment's screen. Wide enough for a file manager beside the
 * app's window, for the scenarios that drag a clip onto one
 * (lib/fileManager.mjs: the 1200 px window, a 20 px gap, the 600 px
 * manager, 1820 px in all from a window at the left edge): 1920 by 1080 is
 * the smallest common screen that holds them.
 */
const SCREEN = { width: 1920, height: 1080 };

/**
 * The same as Xvfb's arguments, for a shell to fill in: from 26.1 on its
 * monitor, which windows are placed by, stays at 1280 by 1024 unless it's
 * made anew after the screen (`-crtcs`, which an older one doesn't know).
 */
const XVFB_SCREEN = `-screen 0 ${SCREEN.width}x${SCREEN.height}x24$(Xvfb -help 2>&1 | grep -q -e -crtcs && echo " -crtcs 1")`;

/** What each display environment needs installed, by package manager. */
const ENV_PACKAGES = {
  x11: { apt: [], dnf: [], pacman: [] },
  weston: { apt: ["weston"], dnf: ["weston"], pacman: ["weston"] },
  gnome: { apt: ["gnome-shell", "libglib2.0-bin"], dnf: ["gnome-shell"], pacman: ["gnome-shell"] },
};

/** Whose GNOME Shell is older than the tests' extension (gnome-shell/) is written for, and its version. */
const OLD_GNOME = { "ubuntu-22.04": 42, "debian-12": 43 };

/** perf, by package manager (with binutils, whose c++filt names Rust's symbols). */
const PERF_PACKAGES = { apt: ["linux-perf", "binutils"], dnf: ["perf", "binutils"], pacman: ["perf", "binutils"] };

/** What perf needs of podman: the kernel's sampling, which a container's defaults refuse. */
const PERF_PODMAN = ["--security-opt", "seccomp=unconfined"];

/** What each GPU needs installed, by package manager: NVIDIA's libraries come with its CDI device. */
const GPU_PACKAGES = {
  nvidia: { apt: [], dnf: [], pacman: [] },
  dri: {
    apt: ["libgl1-mesa-dri", "libegl-mesa0", "libgbm1"],
    dnf: ["mesa-dri-drivers", "mesa-libEGL", "mesa-libgbm"],
    pacman: ["mesa"],
  },
};
/** The host's render nodes (/dev/dri/renderD*), by name. */
const renderNodes = () =>
  (existsSync("/dev/dri") ? readdirSync("/dev/dri") : []).filter((name) => name.startsWith("renderD"));
/** How each GPU gets into the container (podman's options). */
const GPU_DEVICES = {
  nvidia: () => ["--device", "nvidia.com/gpu=all"],
  // The render nodes only (renderD*), not the card* nodes, which also drive
  // the displays (KMS): drawing needs no more. They belong to the render
  // group: rootless podman drops the user's groups unless asked to keep them
  // (crun only), and keep-groups keeps all the user's supplementary groups.
  dri: () => [...renderNodes().flatMap((name) => ["--device", `/dev/dri/${name}`]), "--group-add", "keep-groups"],
};

/** What the document portal needs of podman: FUSE, and the right to mount its folder (in the container's own namespace). */
const FUSE_PODMAN = existsSync("/dev/fuse") ? ["--device", "/dev/fuse", "--cap-add", "SYS_ADMIN"] : [];

// In each: `install`, our package with what its own dependencies bring and no
// more, so a library it doesn't ask for is found missing; then `tools`, what
// the tests need, with `files`, the file manager for the scenarios that drop
// a clip on one: Nautilus, or Dolphin where Nautilus is 49 or newer, which
// doesn't run as root, as everything in a cell does.
const APT = (image, files = "nautilus") => ({
  image,
  kind: "deb",
  pm: "apt",
  files,
  install: `export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq /pkg/app.deb`,
  // The WebDriver package was renamed in Ubuntu 26.04 (webkitgtk-webdriver).
  // The file manager is about 50 to 60 s more to install. GTK 3 for python,
  // which the tests' own apps to drag from and drop on run in
  // (lib/fileManager.mjs, lib/archives.mjs); the document portal, and FUSE
  // for it, for drop-virtual's file from a sandboxed app; File Roller, for it
  // to drag a video out of a zip (before 43 it can: Ubuntu 22.04's); file, to
  // name the binary a crash's core is from; gdb, for the threads of an app
  // that won't quit (lib/threads.mjs).
  tools:
    `driver=$(apt-cache policy webkit2gtk-driver | grep -q "Candidate: [0-9]" && echo webkit2gtk-driver || echo webkitgtk-webdriver) && ` +
    `apt-get install -y -qq $driver xvfb xauth openbox xdotool dbus procps $FILES python3-gi gir1.2-gtk-3.0 xdg-desktop-portal fuse3 file-roller file gdb $EXTRA`,
});
const DNF = (image) => ({
  image,
  kind: "rpm",
  pm: "dnf",
  files: "dolphin",
  // Workstation as installed first: GStreamer's openh264 plugin over the
  // noopenh264 stub, both from Fedora's own repository (Cisco's, enabled in
  // the image, would bring the real library at once). The app's rpm then
  // swaps the stub for Cisco's openh264 by its `(openh264 if noopenh264)`,
  // and "h264:" says what came of it.
  install:
    `dnf install -y -q --disablerepo=fedora-cisco-openh264 noopenh264 gstreamer1-plugin-openh264 && ` +
    `dnf install -y -q /pkg/app.rpm`,
  tools: `dnf install -y -q webkitgtk6.0 xorg-x11-server-Xvfb xorg-x11-xauth openbox xdotool dbus-daemon procps-ng $FILES python3-gobject gtk3 xdg-desktop-portal fuse3 file gdb $EXTRA`,
  installed: `echo "h264: $(rpm -q openh264 noopenh264 gstreamer1-plugin-openh264 | tr '\\n' ' ')"`,
});
// Arch: the libraries the .deb's binaries link, from Arch, and the .deb unpacked over /.
const PACMAN = (image) => ({
  image,
  kind: "deb",
  pm: "pacman",
  files: "dolphin",
  install:
    // What an Arch package of ours would have to depend on beyond WebKitGTK: alsa-lib (the app
    // links ALSA for the player's sound), and GStreamer's plugins, optional for WebKitGTK there,
    // without which its web process aborts at the first sound ("autoaudiosink not found").
    `pacman -Syu --noconfirm --needed webkit2gtk-4.1 gtk3 libsoup3 alsa-lib gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav glycin bubblewrap libarchive && ` +
    `mkdir -p /tmp/deb && cd /tmp/deb && bsdtar -xf /pkg/app.deb && tar -xf data.tar.* -C / && cd / && ` +
    // pacman's hooks can't all run in a container: GTK's settings schemas by hand.
    `glib-compile-schemas /usr/share/glib-2.0/schemas`,
  tools:
    `pacman -S --noconfirm --needed webkitgtk-6.0 xorg-server-xvfb xorg-xauth openbox xdotool dbus procps-ng $FILES python-gobject xdg-desktop-portal fuse3 file gdb $EXTRA && ` +
    `glib-compile-schemas /usr/share/glib-2.0/schemas`,
  // Images decode through glycin's loaders, each in a bubblewrap sandbox, as
  // on a desktop; bubblewrap makes namespaces, which rootless podman allows
  // only a privileged container (still with no more than the user's rights).
  podman: ["--privileged"],
});

/** Name: how to install there. Images as their registries name them. */
const DISTROS = {
  "ubuntu-22.04": APT("docker.io/library/ubuntu:22.04"),
  "ubuntu-24.04": APT("docker.io/library/ubuntu:24.04"),
  "ubuntu-26.04": APT("docker.io/library/ubuntu:26.04", "dolphin"),
  "mint-22.3": APT("docker.io/linuxmintd/mint22.3-amd64"),
  "debian-12": APT("docker.io/library/debian:12"),
  "debian-13": APT("docker.io/library/debian:13"),
  "fedora-43": DNF("registry.fedoraproject.org/fedora:43"),
  "fedora-44": DNF("registry.fedoraproject.org/fedora:44"),
  arch: PACMAN("docker.io/library/archlinux:latest"),
  cachyos: PACMAN("docker.io/cachyos/cachyos:latest"),
};

const { values: opts, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    only: { type: "string" },
    env: { type: "string", default: "x11" },
    scheme: { type: "string", default: "light" },
    gpu: { type: "string" },
    profile: { type: "boolean" },
    parallel: { type: "string", default: "1" },
  },
});
const [packages, ...rest] = positionals;
if (!packages) {
  console.error(
    "usage: node tests/e2e/distros.mjs <folder with the .deb and .rpm> [--only a,b] [--env x11|weston|gnome] [--scheme light|dark] [--gpu nvidia|dri] [--profile] [--parallel N] [-- run.mjs options]",
  );
  process.exit(2);
}
if (process.platform !== "linux") {
  console.error("distros.mjs is for Linux: elsewhere, runners.mjs drives the app on a test computer");
  process.exit(2);
}
const podman = (process.env.E2E_PODMAN ?? "podman").split(" ");
const which = (cmd) => spawnSync("sh", ["-c", `command -v ${cmd}`], { encoding: "utf8" }).stdout.trim();
// The test tools, from this computer, into each container (read-only).
const node = path.resolve(process.env.E2E_NODE ?? path.dirname(path.dirname(process.execPath)));
if (!existsSync(path.join(node, "bin", "node"))) throw new Error(`no bin/node in ${node} (E2E_NODE)`);
const tauriDriver = process.env.TAURI_DRIVER ?? which("tauri-driver");
if (!tauriDriver) throw new Error("no tauri-driver: put it on PATH or set TAURI_DRIVER");
if (!which(podman[0])) throw new Error(`no ${podman[0]}: install podman or set E2E_PODMAN`);
const work = process.env.E2E_WORK ?? path.join(here, "out", "distros");
// What can't run is said before the first cell: each takes minutes.
const names = opts.only?.split(",") ?? Object.keys(DISTROS);
const unknown = names.filter((n) => !Object.hasOwn(DISTROS, n));
if (unknown.length) throw new Error(`no distro ${unknown.join(", ")} (there are: ${Object.keys(DISTROS).join(", ")})`);
if (!Object.hasOwn(ENV_PACKAGES, opts.env))
  throw new Error(`no environment ${opts.env} (there are: ${Object.keys(ENV_PACKAGES).join(", ")})`);
if (!["light", "dark"].includes(opts.scheme)) throw new Error(`no scheme ${opts.scheme} (light, dark)`);
if (opts.gpu && !Object.hasOwn(GPU_PACKAGES, opts.gpu))
  throw new Error(`no GPU ${opts.gpu} (there are: ${Object.keys(GPU_PACKAGES).join(", ")})`);
if (opts.gpu === "dri" && !renderNodes().length)
  throw new Error("--gpu dri: this computer has no render node (/dev/dri/renderD*) to pass on");
if (opts.profile) {
  const ubuntu = names.filter((n) => /^(ubuntu|mint)/.test(n));
  if (ubuntu.length)
    throw new Error(`--profile: no perf for ${ubuntu.join(", ")} here (its perf must match the host's kernel)`);
}
if (opts.env === "gnome") {
  const old = names.filter((n) => OLD_GNOME[n]);
  if (old.length)
    throw new Error(
      `--env gnome: the tests' extension needs GNOME 45 or newer (${old.map((n) => `${n} has ${OLD_GNOME[n]}`).join(", ")})`,
    );
}
if (opts.env !== "x11" && opts.parallel !== "1")
  throw new Error(`--parallel gives each app an X display of its own: not with --env ${opts.env}`);
/** The package of each kind the chosen distributions take, from the folder given. */
const pkgs = Object.fromEntries(
  [...new Set(names.map((n) => DISTROS[n].kind))].map((kind) => {
    const found = readdirSync(packages, { recursive: true })
      .map(String)
      .filter((f) => f.endsWith(`.${kind}`));
    // Tauri leaves each version's beside the last: which one is meant isn't ours to guess.
    if (found.length !== 1)
      throw new Error(
        found.length ? `more than one .${kind} in ${packages}: ${found.join(", ")}` : `no .${kind} in ${packages}`,
      );
    return [kind, found[0]];
  }),
);
/** The variables a cell sets for itself, and this script's own: not passed on. */
const OURS = new Set([
  "E2E_PODMAN",
  "E2E_SEED",
  "E2E_WORK",
  "E2E_OUT",
  "E2E_RESET_DATA",
  "E2E_SCHEME",
  "E2E_DISPLAY",
  "E2E_DRIVER_PORT",
  "E2E_WORKER",
]);
const passedOn = {
  // What perf.json names the build by, as run.mjs asks: a cell has no git.
  E2E_COMMIT: spawnSync("git", ["-C", here, "describe", "--tags", "--always", "--dirty"], {
    encoding: "utf8",
  }).stdout?.trim(),
  ...Object.fromEntries(Object.entries(process.env).filter(([k]) => /^(E2E|PROFILE)_/.test(k) && !OURS.has(k))),
};
/** The cell's name: the distribution, then what differs from the default. */
const cell = (name) =>
  [name, opts.env !== "x11" && opts.env, opts.scheme !== "light" && opts.scheme, opts.gpu].filter(Boolean).join("-");

/**
 * Shell to follow a compositor just put in the background: waits till
 * `check` says it's ready, or ends the cell with its `log`'s last lines when
 * it stops first or isn't in two minutes (a busy computer takes its time).
 * No single quotes: it may be put between some.
 */
const untilReady = (compositor, check, log) =>
  `pid=$!; for i in $(seq 240); do ${check} && break; kill -0 $pid 2>/dev/null || break; sleep 0.5; done; ` +
  `${check} || { echo "${compositor} never got ready:"; tail -n 40 ${log}; exit 5; }`;
/** The compositor's socket is there. */
const LISTENS = '[ -S "$XDG_RUNTIME_DIR/wl-e2e" ]';
/** So is GNOME Shell's, it has started, and the tests' extension is on: without it the Shell evaluates nothing. */
const SHELL_READY =
  `${LISTENS} && gdbus call --session --timeout 5 --dest org.gnome.Shell --object-path /org/gnome/Shell ` +
  `--method org.gnome.Shell.Eval "!Main.layoutManager._startingUp" 2>/dev/null | grep -q "true, .true"`;

/** Starts the display environment and runs `run` (a shell command) in it. */
function inEnvironment(run) {
  const dark = opts.scheme === "dark";
  const scheme = [
    `export E2E_SCHEME=${opts.scheme}`,
    // GTK's (WebKit's prefers-color-scheme follows it), and GNOME's own.
    ...(dark ? ["export GTK_THEME=Adwaita:dark"] : []),
  ];
  // NVIDIA's libraries chosen over Mesa's; with dri, Mesa's are the only ones there.
  const gpu =
    opts.gpu === "nvidia"
      ? [
          "export __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/10_nvidia.json GBM_BACKEND=nvidia-drm __GLX_VENDOR_LIBRARY_NAME=nvidia",
        ]
      : [];
  const runtime = 'export XDG_RUNTIME_DIR=$(mktemp -d) && chmod 700 "$XDG_RUNTIME_DIR"';
  const quoted = run.replaceAll("'", "'\\''");
  if (opts.env === "weston")
    return [
      ...scheme,
      ...gpu,
      runtime,
      `weston --backend=headless --renderer=gl --width=${SCREEN.width} --height=${SCREEN.height} --socket=wl-e2e --debug > /out/weston.log 2>&1 &`,
      untilReady("weston", LISTENS, "/out/weston.log"),
      "unset DISPLAY; export WAYLAND_DISPLAY=wl-e2e GDK_BACKEND=wayland E2E_DISPLAY=weston",
      `dbus-run-session -- sh -c '${quoted}'`,
    ].join("\n");
  if (opts.env === "gnome")
    return [
      ...scheme,
      ...gpu,
      runtime,
      // Its own settings (a keyfile: no dconf service needed) and extensions.
      "export GSETTINGS_BACKEND=keyfile XDG_CONFIG_HOME=/tmp/gnome-config",
      "mkdir -p $XDG_DATA_HOME/gnome-shell/extensions && cp -r /repo/tests/e2e/gnome-shell/vodscribe-tests@vodscribe $XDG_DATA_HOME/gnome-shell/extensions/",
      "gsettings set org.gnome.shell disable-user-extensions false",
      `gsettings set org.gnome.shell enabled-extensions "['vodscribe-tests@vodscribe']"`,
      "gsettings set org.gnome.desktop.screensaver lock-enabled false",
      "gsettings set org.gnome.desktop.session idle-delay 0",
      ...(dark ? ["gsettings set org.gnome.desktop.interface color-scheme prefer-dark"] : []),
      // A system bus of its own (the Shell asks for one; no logind on it: it copes).
      "dbus-daemon --session --nofork --address=unix:path=$XDG_RUNTIME_DIR/system_bus > /dev/null 2>&1 &",
      "export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/system_bus",
      "unset DISPLAY",
      `dbus-run-session -- sh -c 'gnome-shell --headless --wayland --no-x11 --virtual-monitor ${SCREEN.width}x${SCREEN.height} --wayland-display wl-e2e > /out/shell.log 2>&1 & ${untilReady("GNOME Shell", SHELL_READY, "/out/shell.log")}; export WAYLAND_DISPLAY=wl-e2e GDK_BACKEND=wayland E2E_DISPLAY=gnome; ${quoted}'`,
    ].join("\n");
  return [
    ...scheme,
    ...gpu,
    `dbus-run-session -- xvfb-run -a -s "${XVFB_SCREEN}" sh -c 'openbox & sleep 1; ${quoted}'`,
  ].join("\n");
}

const summary = [];
let bad = false;
for (const name of names) {
  const distro = DISTROS[name];
  const pkg = pkgs[distro.kind];
  const out = path.join(here, "out", "distros", cell(name));
  // The cell's scratch folder, its data folder in it: with --parallel, the
  // workers' data folders go beside that one, where their tools and model
  // can be hard links to its.
  const scratch = path.join(work, `${cell(name)}-data`);
  const data = path.join(scratch, "data", "app.vodscribe");
  rmSync(out, { recursive: true, force: true });
  rmSync(scratch, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  mkdirSync(data, { recursive: true });
  for (const kept of ["bin", "models"]) {
    const from = process.env.E2E_SEED && path.join(process.env.E2E_SEED, kept);
    if (from && existsSync(from)) cpSync(from, path.join(data, kept), { recursive: true });
  }
  const quote = (a) => `'${a.replaceAll("'", "'\\''")}'`;
  const args = [
    ...rest,
    ...(opts.profile ? ["--profile", "/out/perf"] : []),
    ...(opts.parallel !== "1" ? ["--parallel", opts.parallel] : []),
  ]
    .map(quote)
    .join(" ");
  const files = process.env.E2E_FILE_MANAGER || distro.files;
  const script = [
    "set -e",
    `export FILES=${quote(files)} E2E_FILE_MANAGER=${quote(files)}`,
    `EXTRA="${[
      ...ENV_PACKAGES[opts.env][distro.pm],
      ...(opts.gpu ? GPU_PACKAGES[opts.gpu][distro.pm] : []),
      ...(opts.profile ? PERF_PACKAGES[distro.pm] : []),
    ].join(" ")}"`,
    installing(distro.install),
    ...(distro.installed ? [distro.installed] : []),
    "export XDG_DATA_HOME=/work/data E2E_RESET_DATA=1 VODSCRIBE_NO_UPDATE_CHECK=1 E2E_OUT=/out TAURI_DRIVER=/opt/tools/tauri-driver",
    ...Object.entries(passedOn)
      .filter(([, value]) => value)
      .map(([k, value]) => `export ${k}=${quote(value)}`),
    `echo "installed: $(. /etc/os-release; echo $PRETTY_NAME)"`,
    // An app that can't load its libraries never starts: say which, rather than time out each scenario.
    `missing=$(ldd /usr/bin/vodscribe /usr/bin/vodscribe-worker | grep "not found" || true); if [ -n "$missing" ]; then echo "missing libraries: $missing" | tee /out/run.log; exit 3; fi`,
    installing(distro.tools),
    // Node and tauri-driver come from the host, and may need libraries this distribution hasn't.
    `/opt/node/bin/node --version > /dev/null || { echo "missing: the host's Node doesn't run here; name one from nodejs.org with E2E_NODE" | tee /out/run.log; exit 3; }`,
    `missing=$(ldd /opt/tools/tauri-driver 2>&1 | grep "not found" || true); if [ -n "$missing" ]; then echo "missing libraries for the host's tauri-driver (TAURI_DRIVER names another): $missing" | tee /out/run.log; exit 3; fi`,
    "cd /repo",
    `(${inEnvironment(`exec /opt/node/bin/node tests/e2e/run.mjs /usr/bin/vodscribe ${args}`)}) > /out/run.log 2>&1`,
  ].join("\n");
  console.log(`== ${cell(name)} (${distro.image}, ${path.basename(pkg)})`);
  const run = spawnSync(
    podman[0],
    [
      ...podman.slice(1),
      "run",
      "--rm",
      ...FUSE_PODMAN,
      ...(distro.podman ?? []),
      ...(opts.gpu ? GPU_DEVICES[opts.gpu]() : []),
      ...(opts.profile ? PERF_PODMAN : []),
      "-v",
      `${repo}:/repo:ro`,
      "-v",
      `${path.resolve(packages, pkg)}:/pkg/app.${distro.kind}:ro`,
      "-v",
      `${node}:/opt/node:ro`,
      "-v",
      `${tauriDriver}:/opt/tools/tauri-driver:ro`,
      "-v",
      `${scratch}:/work`,
      "-v",
      `${out}:/out`,
      distro.image,
      "bash",
      "-c",
      script,
    ],
    { stdio: ["ignore", "inherit", "inherit"] },
  );
  // The command itself didn't start: no cell will.
  if (run.error) throw new Error(`couldn't run ${podman[0]} (E2E_PODMAN names another): ${run.error.message}`);
  const results = existsSync(path.join(out, "results.json"))
    ? JSON.parse(readFileSync(path.join(out, "results.json"), "utf8"))
    : [];
  const failed = results.filter((r) => !r.ok);
  const skipped = results.filter((r) => r.ok && r.skipped);
  // Passed on a retry, by the flake ledger (run.mjs): counted apart.
  const flaky = results.filter((r) => r.flaky);
  // Passed without the steps that can't run here (run.mjs, ctx.leftOut): no pass either.
  const inPart = results.filter((r) => r.ok && !r.skipped && !r.flaky && r.leftOut?.length);
  const named = (list) =>
    list.map((r) => (r.leftOut?.length ? `${r.name} (left out: ${r.leftOut.join("; ")})` : r.name)).join(", ");
  const line =
    results.length === 0
      ? `${unfinished(out)} (exit ${run.status ?? run.signal ?? run.error?.message})`
      : `${results.length - failed.length - skipped.length - flaky.length - inPart.length} of ${results.length} passed` +
        (inPart.length ? `; in part: ${named(inPart)}` : "") +
        (skipped.length ? `; skipped: ${named(skipped)}` : "") +
        (flaky.length ? `; flaky: ${named(flaky)}` : "") +
        (failed.length ? `; failed: ${named(failed)}` : "") +
        // Each scenario passed, and the run failed all the same.
        (run.status !== 0 && !failed.length ? `; ended with exit ${run.status ?? run.signal}` : "");
  if (run.status !== 0 || results.length === 0 || failed.length) bad = true;
  console.log(`   ${line}`);
  summary.push(`${cell(name)}: ${line}`);
  rmSync(scratch, { recursive: true, force: true });
}
console.log(`\n${summary.join("\n")}`);
process.exit(bad ? 1 : 0);

/** Shell that runs `install`, and ends the cell if it fails: a list of commands, where `set -e` stops for the last alone. */
function installing(install) {
  return `{ ${install}; } >> /out/install.log 2>&1 || { tail -n 20 /out/install.log; exit 4; }`;
}

/** How far a cell without results got, by the logs in its folder `out`. */
function unfinished(out) {
  const [run, install] = ["run.log", "install.log"].map((f) => path.join(out, f));
  if (existsSync(run)) return `no results: see ${run}`;
  if (existsSync(install)) return `the install failed: see ${install}`;
  return "the container didn't start";
}
