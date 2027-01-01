// The library helpers scenarios share (data.mjs): where the library is and
// where a VOD's files are, the folders the tests never touch, what emptying
// one keeps, a file's VOD made a site's as if added by its link, and the real
// yt-dlp and ffmpeg put back over a stand-in a killed run left.

import assert from "node:assert/strict";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir, userInfo } from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, describe, test } from "node:test";

import {
  dataDirs,
  ffmpegAside,
  keptVideo,
  libraryPath,
  makeSiteVod,
  putBackFfmpeg,
  putBackYtDlp,
  refuseOwnLibrary,
  resetData,
  sharedHome,
  vodHome,
  YT_DLP_STAND_IN,
} from "./data.mjs";

const home = mkdtempSync(path.join(tmpdir(), "vodscribe-data-test-"));
const saved = { ...process.env };

before(() => {
  // (HOME's too: a Mac's data folder is in it, whatever else is set.)
  process.env.HOME = home;
  process.env.XDG_DATA_HOME = home;
  process.env.APPDATA = home;
  process.env.LOCALAPPDATA = home;
  mkdirSync(dataDirs()[0], { recursive: true });
  const db = new DatabaseSync(libraryPath());
  db.exec(`CREATE TABLE vods (id INTEGER PRIMARY KEY, platform TEXT, platform_id TEXT, url TEXT, title TEXT,
    channel TEXT, duration REAL, source_path TEXT, received_ext TEXT, video_ext TEXT, media_path TEXT, chat TEXT, chat_error TEXT, folder TEXT)`);
  db.prepare(
    `INSERT INTO vods VALUES (1, 'local', 'a', 'file:///a.mp4', 'a', NULL, 70, '/a.mp4', NULL, NULL, NULL, 'none', NULL, 'sources/local/1')`,
  ).run();
  db.close();
});

after(() => {
  process.env = saved;
  rmSync(home, { recursive: true, force: true });
});

const vod = () => {
  const db = new DatabaseSync(libraryPath(), { readOnly: true });
  try {
    return { ...db.prepare("SELECT * FROM vods WHERE id = 1").get() };
  } finally {
    db.close();
  }
};

test("the library is in the data folder", () => {
  const inHome = process.platform === "darwin" ? path.join(home, "Library", "Application Support") : home;
  assert.equal(libraryPath(), path.join(inHome, "app.vodscribe", "library.sqlite"));
});

/** Runs `fn` with these variables set (undefined: not set), then as they were. */
function withEnv(vars, fn) {
  const before = Object.fromEntries(Object.keys(vars).map((k) => [k, process.env[k]]));
  const set = (all) => {
    for (const [k, v] of Object.entries(all)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  };
  set(vars);
  try {
    return fn();
  } finally {
    set(before);
  }
}

/** Every file under `dir`, by its path from it. */
const filesIn = (dir) =>
  readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => path.relative(dir, path.join(e.parentPath, e.name)))
    .sort();

/** A data folder of its own holding a library, the tools and the models: XDG_DATA_HOME for it. */
function libraryFolder() {
  const at = mkdtempSync(path.join(home, "data-"));
  for (const file of ["library.sqlite", "settings.json", "media/1.mp4", "bin/ffmpeg", "models/m.onnx", "gpu/lib.so"]) {
    mkdirSync(path.dirname(path.join(at, "app.vodscribe", file)), { recursive: true });
    writeFileSync(path.join(at, "app.vodscribe", file), file);
  }
  return at;
}

describe("a person's own library is never the tests'", { skip: process.platform !== "linux" }, () => {
  test("a relative XDG_DATA_HOME, which the app leaves for the home's own, is refused", () => {
    for (const relative of ["data", "./data", ".scratch/data", "~/data"])
      withEnv({ XDG_DATA_HOME: relative, E2E_RESET_DATA: "1" }, () => {
        assert.throws(dataDirs, /isn't an absolute path/);
        assert.throws(resetData, /isn't an absolute path/);
      });
  });

  test("the home's own data folder is refused, E2E_RESET_DATA or not", () => {
    const own = path.join(home, ".local", "share");
    mkdirSync(path.join(own, "app.vodscribe"), { recursive: true });
    writeFileSync(path.join(own, "app.vodscribe", "library.sqlite"), "a person's");
    for (const at of [undefined, "", own, `${own}/`, path.join(own, "..", "share")])
      withEnv({ XDG_DATA_HOME: at, E2E_RESET_DATA: "1" }, () =>
        assert.throws(resetData, /this home's own data folder/),
      );
    assert.equal(readFileSync(path.join(own, "app.vodscribe", "library.sqlite"), "utf8"), "a person's");
  });

  test("the user's own is refused under another HOME too", () => {
    const theirs = path.join(userInfo().homedir, ".local", "share");
    assert.notEqual(homedir(), userInfo().homedir);
    withEnv({ XDG_DATA_HOME: theirs }, () => assert.throws(() => refuseOwnLibrary(), /this home's own data folder/));
  });

  test("a link to the home's own, or to its tools, is refused", () => {
    const mine = mkdtempSync(path.join(home, "a-home-"));
    const own = path.join(mine, ".local", "share", "app.vodscribe");
    mkdirSync(path.join(own, "bin"), { recursive: true });
    const whole = mkdtempSync(path.join(home, "linked-"));
    symlinkSync(own, path.join(whole, "app.vodscribe"));
    const tools = mkdtempSync(path.join(home, "linked-"));
    mkdirSync(path.join(tools, "app.vodscribe"));
    symlinkSync(path.join(own, "bin"), path.join(tools, "app.vodscribe", "bin"));
    for (const at of [whole, tools])
      withEnv({ XDG_DATA_HOME: at }, () =>
        assert.throws(() => refuseOwnLibrary([mine]), /this home's own data folder/),
      );
    // One beside it, of the tests' own, isn't.
    withEnv({ XDG_DATA_HOME: path.join(mine, ".local", "share-e2e") }, () => refuseOwnLibrary([mine]));
  });
});

describe("emptying the data folder", { skip: process.platform !== "linux" }, () => {
  test("a folder with a library is refused, and everything in it left", () => {
    const at = libraryFolder();
    const all = filesIn(at);
    for (const allowed of [undefined, "", "0", "yes"])
      withEnv({ XDG_DATA_HOME: at, E2E_RESET_DATA: allowed }, () =>
        assert.throws(resetData, /library\.sqlite exists: set E2E_RESET_DATA=1/),
      );
    assert.deepEqual(filesIn(at), all);
  });

  test("allowed, only the tools and models stay", () => {
    const at = libraryFolder();
    withEnv({ XDG_DATA_HOME: at, E2E_RESET_DATA: "1" }, resetData);
    assert.deepEqual(filesIn(at), [
      "app.vodscribe/bin/ffmpeg",
      "app.vodscribe/gpu/lib.so",
      "app.vodscribe/models/m.onnx",
    ]);
  });

  test("a folder with no library is emptied unasked, and one that isn't there is no error", () => {
    const at = libraryFolder();
    rmSync(path.join(at, "app.vodscribe", "library.sqlite"));
    withEnv({ XDG_DATA_HOME: at, E2E_RESET_DATA: undefined }, resetData);
    assert.equal(existsSync(path.join(at, "app.vodscribe", "settings.json")), false);
    withEnv({ XDG_DATA_HOME: path.join(home, "none-yet"), E2E_RESET_DATA: undefined }, resetData);
  });
});

test("a file's VOD is made a site's, its file gone and its chat known to have none", () => {
  // Each field with something to lose.
  const db = new DatabaseSync(libraryPath());
  db.exec("UPDATE vods SET received_ext = 'mp3', video_ext = 'mp4', media_path = '/kept.mp4', chat = NULL");
  db.close();
  makeSiteVod(1, "twitch", "2901646294");
  assert.deepEqual(vod(), {
    id: 1,
    platform: "twitch",
    platform_id: "2901646294",
    url: "https://www.twitch.tv/videos/2901646294",
    title: "a",
    channel: null,
    duration: 70,
    source_path: null,
    received_ext: null,
    video_ext: null,
    media_path: null,
    chat: "none",
    chat_error: null,
    folder: "sources/local/1",
  });
});

test("the fields given are set, a chat to fetch and a video kept among them", () => {
  const video = path.join(home, "a video.mp4");
  writeFileSync(video, "video");
  makeSiteVod(1, "youtube", "noa29qsTc4g", {
    title: "A stream",
    channel: "Marlowe",
    duration: 14400,
    chat: null,
    video,
  });
  const got = vod();
  assert.equal(got.url, "https://www.youtube.com/watch?v=noa29qsTc4g");
  assert.deepEqual(
    [got.title, got.channel, got.duration, got.chat, got.video_ext, got.media_path],
    ["A stream", "Marlowe", 14400, null, "mp4", keptVideo(1, "mp4")],
  );
  assert.equal(readFileSync(keptVideo(1, "mp4"), "utf8"), "video", "copied in where the app keeps it");
});

test("a field it doesn't know, a site it has no link for or a VOD that isn't there is refused", () => {
  assert.throws(() => makeSiteVod(1, "twitch", "1", /** @type {any} */ ({ thumb: "x" })), /doesn't set thumb/);
  assert.throws(() => makeSiteVod(1, "vimeo", "1"), /no link/);
  assert.throws(() => makeSiteVod(2, "twitch", "1"), /no VOD 2/);
});

test("a VOD's files are in the folder its row names, and one without in the shared folder", () => {
  assert.equal(vodHome(1), path.join(dataDirs().at(-1), "sources", "local", "1"));
  assert.equal(keptVideo(1, "mp4"), path.join(vodHome(1), "media", "1.mp4"));
  const db = new DatabaseSync(libraryPath());
  db.exec("INSERT INTO vods (id, folder) VALUES (3, NULL)");
  db.close();
  assert.equal(vodHome(3), sharedHome());
  assert.throws(() => vodHome(4), /no VOD 4/);
});

/** A bin folder of its own holding `files` (name: contents). */
const binWith = (files) => {
  const bin = mkdtempSync(path.join(home, "bin-"));
  for (const [name, text] of Object.entries(files)) writeFileSync(path.join(bin, name), text);
  return bin;
};
const standIn = `#!/bin/sh\n# The e2e tests' ${YT_DLP_STAND_IN} (tests/e2e/lib/siteVod.mjs).\nexit 1\n`;

test("a stand-in left over the real yt-dlp is replaced by the real one", () => {
  const bin = binWith({ "yt-dlp": standIn, "yt-dlp.e2e-real": "the real one" });
  assert.match(putBackYtDlp(bin), /put the real yt-dlp back/);
  assert.equal(readFileSync(path.join(bin, "yt-dlp"), "utf8"), "the real one");
  assert.equal(existsSync(path.join(bin, "yt-dlp.e2e-real")), false);
});

test("a stand-in with no real one aside is removed, for setup to download it", () => {
  const bin = binWith({ "yt-dlp": standIn });
  assert.match(putBackYtDlp(bin), /removed a test's yt-dlp stand-in/);
  assert.equal(existsSync(path.join(bin, "yt-dlp")), false);
});

test("the real one moved aside, with nothing in its place, comes back", () => {
  const bin = binWith({ "yt-dlp.e2e-real": "the real one" });
  assert.match(putBackYtDlp(bin), /put the real yt-dlp back/);
  assert.equal(readFileSync(path.join(bin, "yt-dlp"), "utf8"), "the real one");
});

test("the real yt-dlp, or none, is left as it is", () => {
  const real = binWith({ "yt-dlp": "#!/usr/bin/env python3\n# yt-dlp\n" });
  assert.equal(putBackYtDlp(real), null);
  assert.equal(readFileSync(path.join(real, "yt-dlp"), "utf8"), "#!/usr/bin/env python3\n# yt-dlp\n");
  assert.equal(putBackYtDlp(binWith({})), null);
  assert.equal(putBackYtDlp(path.join(home, "no-bin")), null);
});

test("what a killed run's yt-dlp stand-in was told to say goes with it, whatever else is there", () => {
  for (const files of [{ "yt-dlp": standIn, "yt-dlp.e2e-real": "the real one" }, { "yt-dlp": "the real one" }, {}]) {
    const bin = binWith({ ...files, "yt-dlp.gone": "" });
    putBackYtDlp(bin);
    assert.equal(existsSync(path.join(bin, "yt-dlp.gone")), false, Object.keys(files).join(", "));
  }
});

describe("ffmpeg stood in for", { skip: process.platform === "win32" }, () => {
  const SCRIPT = "#!/bin/sh\n# A test's.\nexit 1\n";
  /** What `bin` holds: { name: contents }. */
  const inside = (bin) => Object.fromEntries(readdirSync(bin).map((f) => [f, readFileSync(path.join(bin, f), "utf8")]));

  test("a stand-in a killed run left goes: the real one back, or none, and PATH's is used", () => {
    const over = binWith({ ffmpeg: SCRIPT, "ffmpeg.e2e-real": "the real one" });
    assert.match(putBackFfmpeg(over), /put the real ffmpeg back/);
    assert.deepEqual(inside(over), { ffmpeg: "the real one" });
    const alone = binWith({ ffmpeg: SCRIPT });
    assert.match(putBackFfmpeg(alone), /removed a test's ffmpeg stand-in/);
    assert.deepEqual(inside(alone), {});
    const aside = binWith({ "ffmpeg.e2e-real": "the real one" });
    putBackFfmpeg(aside);
    assert.deepEqual(inside(aside), { ffmpeg: "the real one" });
    const real = binWith({ ffmpeg: "the real one" });
    assert.equal(putBackFfmpeg(real), null);
    assert.deepEqual(inside(real), { ffmpeg: "the real one" });
    assert.equal(putBackFfmpeg(path.join(home, "no-bin")), null);
  });

  test("the app's own is moved aside for one, and comes back once", () => {
    const bin = binWith({ ffmpeg: "the real one" });
    const { ffmpeg, real, putBack } = ffmpegAside(bin);
    assert.deepEqual([ffmpeg, real], [path.join(bin, "ffmpeg"), path.join(bin, "ffmpeg.e2e-real")]);
    writeFileSync(ffmpeg, SCRIPT);
    putBack();
    putBack();
    assert.deepEqual(inside(bin), { ffmpeg: "the real one" });
  });

  test("a stand-in left in place is never taken for the real one, aside or not", () => {
    const bin = binWith({ ffmpeg: SCRIPT, "ffmpeg.e2e-real": "the real one" });
    const { ffmpeg, putBack } = ffmpegAside(bin);
    assert.deepEqual(inside(bin), { "ffmpeg.e2e-real": "the real one" });
    writeFileSync(ffmpeg, SCRIPT);
    putBack();
    assert.deepEqual(inside(bin), { ffmpeg: "the real one" });

    // None of the app's own: PATH's is what the stand-in passes on to.
    const onPath = binWith({ ffmpeg: SCRIPT });
    chmodSync(path.join(onPath, "ffmpeg"), 0o755);
    const before = process.env.PATH;
    process.env.PATH = `${onPath}${path.delimiter}${before}`;
    try {
      const none = binWith({ ffmpeg: SCRIPT });
      const aside = ffmpegAside(none);
      assert.equal(aside.real, path.join(onPath, "ffmpeg"));
      writeFileSync(aside.ffmpeg, SCRIPT);
      aside.putBack();
      assert.deepEqual(inside(none), {});
    } finally {
      process.env.PATH = before;
    }
  });
});
