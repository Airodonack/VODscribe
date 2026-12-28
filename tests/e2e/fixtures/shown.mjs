// What a version shows of its library and settings, as plain rows: read from
// 0.7.3 as make-0.7.3-library.mjs leaves its library (shown-0.7.3.json), and
// from this version once it has opened that one (scenarios/upgrade-0.7.3.mjs).
// Only commands and fields both versions have.

/** Seconds as they're compared: to the millisecond, the rest a sum's rounding. */
const at = (seconds) => (typeof seconds === "number" ? Math.round(seconds * 1000) / 1000 : (seconds ?? null));

const mark = (m) => ({
  id: m.id,
  vod: m.vod_id,
  kind: m.kind,
  start: at(m.start),
  end: at(m.end),
  text: m.text,
  icon: m.icon ?? null,
  category: m.category ?? null,
  note: m.note ?? null,
  cast: m.cast ?? [],
  source: m.source,
});

const clip = (c) => ({
  id: c.id,
  vod: c.vod_id,
  start: at(c.start),
  end: at(c.end),
  length: at(c.length),
  title: c.title,
  status: c.status,
  encoding: c.encoding,
});

/** The words searched for: said, written in chat, and written by one chatter. */
const SEARCHES = ["tranquility", "lighthouse", "in:chat stone", "from:nightowl42", "from:@ada", "welcome"];

/** Everything `app` (App, lib/app.mjs) shows of its library and settings. */
export async function shown(app) {
  const vods = [];
  for (const v of await app.invoke("list_vods")) {
    const [lines, stretches, clips, marks, annotations, [chat]] = await Promise.all([
      app.invoke("transcript", { vodId: v.id }),
      app.invoke("transcript_stretches", { vodId: v.id }),
      app.invoke("list_clips", { vodId: v.id }),
      app.invoke("list_marks", { vodId: v.id }),
      app.invoke("vod_annotations", { vodId: v.id }),
      app.invoke("chat_windows", { vodId: v.id, ranges: [[0, 1e6]], cap: 1000 }),
    ]);
    vods.push({
      id: v.id,
      platform: v.platform,
      title: v.title,
      channel: v.channel,
      duration: at(v.duration),
      published: v.published,
      started: v.started_at ?? null,
      status: v.status,
      transcribed: v.transcribed,
      error: v.error,
      chat: v.chat,
      media: v.media,
      audioOnly: v.audio_only,
      lines: lines.map((l) => [at(l.start), at(l.end), l.speaker ?? null, l.text]),
      stretches: stretches.map((s) => [at(s.start), at(s.end), s.status, at(s.reached)]),
      messages: chat.messages.map((m) => [at(m.time), m.author, m.color, m.kind, m.amount, m.parts]),
      clips: clips.map(clip),
      marks: marks.map(mark),
      annotations,
    });
  }
  const edits = [];
  for (const e of await app.invoke("list_edits")) {
    const [{ pieces }, clips, marks, lines] = await Promise.all([
      app.invoke("get_edit", { id: e.id }),
      app.invoke("edit_clips", { id: e.id }),
      app.invoke("edit_marks", { id: e.id }),
      app.invoke("edit_lines", { id: e.id }),
    ]);
    edits.push({
      id: e.id,
      title: e.title,
      status: e.status,
      current: e.current,
      length: at(e.length),
      pieces: pieces.map((p) => ({
        vod: p.vod_id,
        vodTitle: p.vod_title,
        start: at(p.start),
        end: at(p.end),
        // Till format 46: what was struck out of it, each now a split.
        struck: (p.struck ?? []).map(([a, b]) => [at(a), at(b)]),
        title: p.title,
        group: p.group?.title ?? null,
        hole: p.hole,
      })),
      clips: clips.map(clip),
      marks: marks.map(mark),
      lines: lines.map((l) => [at(l.start), l.text]),
    });
  }
  const searches = {};
  for (const query of SEARCHES) {
    const { hits } = await app.invoke("search", { query, filter: {} });
    searches[query] = hits.map((h) => [h.vod_id, h.source, at(h.time), h.author]).sort();
  }
  return {
    order: await app.invoke("library_order"),
    vods,
    edits,
    searches,
    settings: await app.invoke("get_settings"),
    timeline: await app.invoke("get_timeline"),
  };
}
