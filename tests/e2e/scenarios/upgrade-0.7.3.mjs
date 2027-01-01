// Upgrading from 0.7.3: a library and settings that release left with every
// kind of row it keeps (fixtures/, made by make-0.7.3-library.mjs, which
// lists them), its files where 0.7.3 had them. This version shows all of it
// as 0.7.3 did (shown-0.7.3.json, what 0.7.3 itself showed): each VOD with
// its lines, stretches, chat, clips, chapters, highlights and cast, each edit
// with its pieces, clips and marks, the library's order, what searches find,
// the settings with their key bindings, and the timeline. But for two things
// meant to change:
//
//   - a stretch struck out of a piece is taken out of it: the piece is split
//     there, and plays what it did (format 46);
//   - a kept piece's line, which 0.7.3 ran together, has its spaces back
//     (format 48).
//
// An edit opens in the page with its pieces, and a copy of 0.7.3's library
// is kept beside the upgraded one.

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

import { shown } from "../fixtures/shown.mjs";
import { checkFormat } from "../fixtures/upgrade-matrix.mjs";
import { MINUTE, until } from "../lib/app.mjs";
import { dataDirs, libraryPath, oldLibrary } from "../lib/data.mjs";
import { ffmpeg, LANDED, landedTwice, longSpeech, minute, videos } from "../lib/fixtures.mjs";

const VERSION = "0.7.3";
/** Its library's format. */
const FROM = 43;
const fixtures = path.dirname(LANDED);

/** `rows` of 0.7.3's library, as it was before the upgrade: the copy kept of it. */
function before(sql) {
  const copy = path.join(dataDirs()[0], `library-kept-v${FROM}.sqlite`);
  if (!existsSync(copy)) throw new Error(`no copy of the ${VERSION} library at ${copy}`);
  const db = new DatabaseSync(copy, { readOnly: true });
  try {
    return db.prepare(sql).all();
  } finally {
    db.close();
  }
}

/** What 0.7.3 showed, as this version is to: the two changes made to it. */
function expected() {
  const was = JSON.parse(readFileSync(path.join(fixtures, `shown-${VERSION}.json`), "utf8"));
  // The kept pieces' lines, their words run together: with the spaces back.
  const lines = before(`SELECT text, words FROM segments JOIN vods ON vods.id = vod_id WHERE platform = 'realized'`);
  const spaced = new Map(
    lines.map(({ text, words }) => {
      const said = JSON.parse(words).map((w) => w.text);
      if (said.length < 2 || said.join("") !== text)
        throw new Error(`the fixture's kept line isn't its words run together: ${text}`);
      return [text, said.join(" ")];
    }),
  );
  if (!spaced.size) throw new Error("the fixture has no kept piece with a line");
  let struck = 0;
  for (const edit of was.edits) {
    edit.lines = edit.lines.map(([start, text]) => [start, spaced.get(text) ?? text]);
    edit.pieces = edit.pieces.flatMap(({ struck: out, ...piece }) => {
      struck += out.length;
      const cuts = [piece.start, ...out.flat(), piece.end];
      return Array.from({ length: cuts.length / 2 }, (_, i) => ({
        ...piece,
        start: cuts[2 * i],
        end: cuts[2 * i + 1],
        struck: [],
      }));
    });
  }
  if (!struck) throw new Error("the fixture has no piece with a stretch struck out");
  return was;
}

/** Where `is` differs from `was`, each place as its path and both values. */
function differences(was, is, at = "") {
  const both = [was, is].every((v) => v && typeof v === "object" && !Array.isArray(v));
  const lists = Array.isArray(was) && Array.isArray(is) && was.length === is.length;
  if (!both && !lists)
    return JSON.stringify(was) === JSON.stringify(is)
      ? []
      : [`${at}: ${JSON.stringify(is)}, not ${JSON.stringify(was)}`];
  return [...new Set([...Object.keys(was), ...Object.keys(is)])].flatMap((key) =>
    differences(was[key], is[key], at ? `${at}.${key}` : key),
  );
}

export default {
  name: "upgrade-0.7.3",
  // What a person should see at the checkpoint (verify.mjs).
  expects: {
    "upgraded-0.7.3":
      "In the dark theme, the edit Two VODs is open with four pieces in the lane over its waveform, The landing twice, The picture and a last one, and one clip in the bar under it. The library lists minute, landed-10-minutes, Marlowe on video, Ten minutes with Marlowe (saying Paused over a progress line) and more below.",
  },
  before(ctx) {
    // The files the library names: those the app reads where they are…
    const made = path.join(ctx.out, "fixtures");
    const files = [longSpeech(made), landedTwice(made), minute(made), videos(made).video];
    if (files.some((f) => path.dirname(f) !== made)) throw new Error(`the files aren't all in ${made}`);
    const data = dataDirs().at(-1);
    oldLibrary(fixtures, VERSION, { "{FIXTURES}": fixtures, "{MADE}": made, "{DATA}": data });
    copyFileSync(path.join(fixtures, `layers-${VERSION}.json`), path.join(dataDirs()[0], "layers.json"));
    // …and those in its own folders: downloads, a file received, clips, an edit, and VODs' pictures.
    const db = new DatabaseSync(libraryPath(), { readOnly: true });
    const own = db
      .prepare(
        `SELECT media_path AS file FROM vods UNION SELECT audio_path FROM vods
         UNION SELECT source_path FROM vods UNION SELECT file_path FROM renders`,
      )
      .all()
      .map((r) => r.file)
      .filter((file) => file?.startsWith(data));
    const pictures = db.prepare("SELECT thumb FROM vods WHERE thumb != ''").all();
    db.close();
    for (const file of own) {
      mkdirSync(path.dirname(file), { recursive: true });
      copyFileSync(/\.(mp4|mov)$/.test(file) ? videos(made).video : LANDED, file);
    }
    mkdirSync(path.join(data, "thumbs"), { recursive: true });
    for (const { thumb } of pictures)
      execFileSync(ffmpeg(), [
        "-loglevel",
        "error",
        "-y",
        "-i",
        minute(made),
        "-frames:v",
        "1",
        path.join(data, "thumbs", thumb),
      ]);
  },
  async run(app, ctx) {
    await app.toLibrary();
    const format = checkFormat(VERSION, FROM);
    const [{ user_version: kept }] = before("PRAGMA user_version");
    if (kept !== FROM) throw new Error(`the kept copy is at format ${kept}, not ${FROM}`);

    const was = expected();
    const is = await shown(app);
    const wrong = differences(was, is);
    for (const difference of wrong) app.log(difference);
    if (wrong.length) throw new Error(`shows ${wrong.length} things as ${VERSION} didn't, first ${wrong[0]}`);

    // The edit whose videos are all files here: opened, it asks no site for one.
    const both = was.edits.find((e) => e.title === "Two VODs");
    await app.click(`.vod.edit[data-key="-${both.id}"] button.main`);
    await until(
      "its pieces",
      async () =>
        (await app.js(`return document.querySelectorAll("section.edit-view .piece").length`)) === both.pieces.length,
      MINUTE,
    );
    await ctx.checkpoint(`upgraded-${VERSION}`);
    const { logged, from } = await app.pageErrors();
    if (logged.length) throw new Error(`the page logged errors: ${logged.join(" | ")}`);
    app.log(
      `${VERSION}: format ${FROM} to ${format}; ${is.vods.length} VODs and ${is.edits.length} edits shown as they were; no error logged from ${from} ms after the page began`,
    );
  },
};
