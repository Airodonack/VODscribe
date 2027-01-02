use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, Row, ffi, params};
use serde::{Deserialize, Serialize};

use crate::chat::{ChatMessage, ChatPart, Kind};
use crate::edits::MarkAt;
use crate::fetch::VodInfo;
use crate::homes::Home;
use crate::settings::ClipEncoding;
use crate::stretches::Transcribed;
use crate::time::{Flicks, Rate};
use crate::transcript::{Segment, Word};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Waiting to download.
    Queued,
    Downloading,
    /// Downloaded, waiting to transcribe.
    Ready,
    Transcribing,
    Paused,
    Done,
    Error,
    /// No request: nothing of the VOD waits or runs, and not all of it is
    /// transcribed. Only a `Vod`'s status, never a stretch's.
    None,
}

impl Status {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Downloading => "downloading",
            Status::Ready => "ready",
            Status::Transcribing => "transcribing",
            Status::Paused => "paused",
            Status::Done => "done",
            Status::Error => "error",
            Status::None => "none",
        }
    }

    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "queued" => Status::Queued,
            "downloading" => Status::Downloading,
            "ready" => Status::Ready,
            "transcribing" => Status::Transcribing,
            "paused" => Status::Paused,
            "done" => Status::Done,
            "none" => Status::None,
            _ => Status::Error,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Vod {
    pub id: i64,
    #[serde(flatten)]
    pub info: VodInfo,
    /// The status of the stretch the row shows (`stretches::summarize`):
    /// running first, then the first waiting, then paused, then the latest
    /// failed; with no request, Done if all of it is transcribed, else None.
    pub status: Status,
    /// 0..1 within the current status, within that stretch.
    pub progress: f64,
    pub error: Option<String>,
    /// That stretch's id; None when there's no request.
    pub stretch: Option<i64>,
    /// How much of it is transcribed: none, some or all.
    pub transcribed: Transcribed,
    /// How many requests there are besides the one shown.
    pub waiting: usize,
    pub added_at: i64,
    pub note: Option<String>,
    /// File name of the local copy of its thumbnail (`Paths::source_thumb`;
    /// the UI fetches it with the `thumbnail` command). `None` until fetched;
    /// `""` if the VOD has no usable image, so it isn't tried again (a file
    /// on this computer: no picture).
    pub thumb: Option<String>,
    /// For a file on this computer, its path. It's read in place, never
    /// changed: the user's own file where it is, or the app's copy of one
    /// received from another app's drop (`received`).
    pub source_path: Option<String>,
    /// Its file is the app's own copy, received from another app's drop
    /// (`Paths::source_received`), deleted with it. The page has no use for it.
    #[serde(skip)]
    pub received: bool,
    /// A video (or audio) kept to play here, from a site other than YouTube,
    /// Twitch and Kick (`Paths::source_video`); the app plays it like a local file.
    pub media: bool,
    /// What plays here (a local file, or the kept video) is audio alone, by its
    /// file type, or a file with no picture in it (`thumb`): the player needs none.
    pub audio_only: bool,
    /// Has transcript segments from a model this version no longer uses (or
    /// from before models were recorded): a stretch done, or begun, with one.
    /// Finished VODs can be re-transcribed; unfinished ones start over when
    /// they resume.
    pub outdated: bool,
    pub chat: ChatStatus,
    /// Why fetching the chat failed, when it did (`ChatStatus::Failed`); what
    /// was fetched before it stopped is kept.
    pub chat_error: Option<String>,
    /// In the library's list. One taken out stays a source, unlisted, while
    /// other clips use it; its work ended when it was taken out (the app's
    /// `delete_vod`, or at the next start for what an older build left).
    pub listed: bool,
    /// Whether the file host has annotations for it (`annotations::look_up`),
    /// as last asked: the library offers them when it has.
    pub annotations: Availability,
    /// It brought in published annotations, and another version of them is
    /// published since (`annotations::Offer::newer`).
    pub annotations_newer: bool,
    /// Its download is under way, waiting, paused or failed part way, with a
    /// part file on this computer and nothing kept yet: the app shows that
    /// file as it is (`pipeline::mark_partial`). False as read from the library.
    pub partial: bool,
    /// The stretches its site has muted (from, to, in seconds), as last
    /// asked (`twitch::muted`): silence in what's downloaded of them since.
    pub muted: Vec<(f64, f64)>,
}

/// Whether annotations are published for a VOD, as the app last found out.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    /// Never asked, or the asking failed (offline, an error).
    #[default]
    Unknown,
    None,
    Available,
}

impl Availability {
    pub(crate) fn as_str(self) -> Option<&'static str> {
        match self {
            Availability::Unknown => None,
            Availability::None => Some("none"),
            Availability::Available => Some("available"),
        }
    }

    pub(crate) fn parse(s: Option<&str>) -> Self {
        match s {
            Some("none") => Availability::None,
            Some("available") => Availability::Available,
            _ => Availability::Unknown,
        }
    }
}

/// Where a VOD's chat replay is.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChatStatus {
    /// Not fetched yet (or fetching).
    Pending,
    Done,
    /// The site has no chat replay for this VOD.
    None,
    /// Fetching failed; `chat_error` says why, and it's tried again later,
    /// carrying on from where it stopped. What it fetched is kept, and shown.
    Failed,
}

impl ChatStatus {
    fn as_str(self) -> Option<&'static str> {
        match self {
            ChatStatus::Pending => None,
            ChatStatus::Done => Some("done"),
            ChatStatus::None => Some("none"),
            ChatStatus::Failed => Some("failed"),
        }
    }

    fn parse(s: Option<&str>) -> Self {
        match s {
            Some("done") => ChatStatus::Done,
            Some("none") => ChatStatus::None,
            Some("failed") => ChatStatus::Failed,
            _ => ChatStatus::Pending,
        }
    }
}

/// What a search looks through. New kinds of filter go here as fields, with
/// defaults that leave a search unfiltered by them.
#[derive(Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchFilter {
    /// Only this VOD.
    pub vod_id: Option<i64>,
    /// What was said (the transcript).
    pub speech: bool,
    /// What chat wrote.
    pub chat: bool,
    /// The window a match's pieces must fit in, in seconds, unless `within:`
    /// is typed; None for the default.
    pub within: Option<f64>,
    /// Who, unless `from:` is typed in the alternative: as `from:` does.
    pub from: Option<String>,
}

impl Default for SearchFilter {
    fn default() -> Self {
        SearchFilter { vod_id: None, speech: true, chat: true, within: None, from: None }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Speech,
    Chat,
}

/// A transcript row's chat: its first messages, and how many it has in all.
#[derive(Serialize, Clone, Debug)]
pub struct ChatWindow {
    pub messages: Vec<ChatLine>,
    pub total: u32,
}

/// The columns `chat_line_row` reads.
const CHAT_LINE: &str = "id, time, author, color, parts, kind, amount";

/// A row of `CHAT_LINE`, its parts still JSON.
struct ChatLineRow(i64, f64, String, Option<String>, String, String, Option<f64>);

fn chat_line_row(r: &Row) -> rusqlite::Result<ChatLineRow> {
    Ok(ChatLineRow(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
}

impl ChatLineRow {
    fn into_line(self) -> Result<ChatLine> {
        let ChatLineRow(id, time, author, color, parts, kind, amount) = self;
        Ok(ChatLine {
            id,
            time,
            author,
            color,
            parts: serde_json::from_str(&parts)?,
            kind: Kind::parse(&kind),
            amount,
            platform: None,
            vod_id: None,
        })
    }
}

/// A chat message as the transcript view shows it.
#[derive(Serialize, Clone, Debug)]
pub struct ChatLine {
    /// Unique in the library; what `chat_matches` returns.
    pub id: i64,
    pub time: f64,
    pub author: String,
    pub color: Option<String>,
    pub parts: Vec<ChatPart>,
    pub kind: Kind,
    pub amount: Option<f64>,
    /// The site its VOD is from, where the list mixes VODs' (an edit's chat).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Its VOD, where the list mixes VODs'.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vod_id: Option<i64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct TextPart {
    pub text: String,
    pub hit: bool,
}

/// How a match has the words searched for, the best first.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// As typed: every phrase whole, unquoted ones too.
    Exact,
    /// The words of the unquoted phrases apart, each phrase's in the order
    /// typed. A quoted one, whole, can be anywhere, as in a match as typed.
    InOrder,
    /// Apart, in any order.
    AnyOrder,
    /// Apart, in any order, and further than the usual window
    /// (`query::DEFAULT_WITHIN`), in the wider one asked for.
    Far,
}

#[derive(Serialize, Clone, Debug)]
pub struct SearchHit {
    pub vod_id: i64,
    pub source: Source,
    /// The chat message's id, or the match's first line's: two matches can
    /// begin in one line, and differ in `lines`.
    pub id: i64,
    /// Where the match starts: its first matched word. For chat, when the
    /// message was sent.
    pub time: f64,
    /// Where the match ends: its last matched word's end (for chat, `time`).
    pub end: f64,
    /// How many lines the match runs over, from the first matched word's to
    /// the last's: `parts` is their words, one after another, a long stretch
    /// between two matched ones cut short with a "…".
    pub lines: usize,
    pub parts: Vec<TextPart>,
    pub fit: Fit,
    /// For chat, who wrote it, and their name color.
    pub author: Option<String>,
    pub color: Option<String>,
}

pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    pub truncated: bool,
    /// Only the matches as typed (`search_exact`): there's room under them
    /// for unquoted words found apart, which `search` looks for too.
    pub more: bool,
    /// Words apart were looked for until there were enough, not everywhere.
    pub stopped: bool,
    /// What the typed text set (`query.rs`), for the page to show.
    pub query: crate::query::QueryInfo,
}

pub struct Db {
    pub(crate) conn: Conn,
    /// Where the library's files are (`Paths`): every path the library
    /// gives is built from these, a row's id and what it records of the
    /// file (its extension); none is stored.
    pub(crate) files: crate::Paths,
    /// The clips the transaction under way has moved to their next revision
    /// (`change`): once each, however many of its writes are changes.
    pub(crate) revised: RefCell<HashSet<i64>>,
    /// How long its writes wait for another connection's (`TURN`, or as the
    /// app starts `SHORT_TURN`).
    turn: Cell<Duration>,
}

const SCHEMA: &str = r#"
CREATE TABLE vods (
    id INTEGER PRIMARY KEY,
    platform TEXT NOT NULL,
    platform_id TEXT NOT NULL,
    url TEXT NOT NULL,
    title TEXT NOT NULL,
    channel TEXT,
    duration REAL,
    thumbnail TEXT,
    published TEXT,
    status TEXT NOT NULL,
    progress REAL NOT NULL DEFAULT 0,
    error TEXT,
    added_at INTEGER NOT NULL,
    UNIQUE (platform, platform_id)
);
CREATE TABLE segments (
    id INTEGER PRIMARY KEY,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL,
    text TEXT NOT NULL,
    words TEXT NOT NULL
);
CREATE INDEX segments_by_vod ON segments (vod_id, start);
CREATE VIRTUAL TABLE segments_fts USING fts5 (
    text, content = 'segments', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER segments_ai AFTER INSERT ON segments BEGIN
    INSERT INTO segments_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER segments_ad AFTER DELETE ON segments BEGIN
    INSERT INTO segments_fts (segments_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
"#;

/// v2: a note shown with a VOD that isn't an error, such as why it ran on the CPU.
const MIGRATE_V2: &str = "ALTER TABLE vods ADD COLUMN note TEXT;";
/// v3: the finished download, so a resumed or retried VOD skips straight to transcription.
const MIGRATE_V3: &str = "ALTER TABLE vods ADD COLUMN audio_path TEXT;";
/// v4: the speech model that produced the transcript.
const MIGRATE_V4: &str = "ALTER TABLE vods ADD COLUMN model TEXT;";
/// v5: the library's order, which the user can rearrange. Starts newest first.
const MIGRATE_V5: &str = "
ALTER TABLE vods ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
UPDATE vods SET position = (
    SELECT count(*) FROM vods AS v WHERE v.added_at > vods.added_at OR (v.added_at = vods.added_at AND v.id > vods.id)
);";
/// v6: deleting a transcript removes its words from the search index right away,
/// rather than leaving them in index pages until a merge.
const MIGRATE_V6: &str = "INSERT INTO segments_fts (segments_fts, rank) VALUES ('secure-delete', 1);";
/// v7: the file name of the VOD's local thumbnail (see `thumbs`).
const MIGRATE_V7: &str = "ALTER TABLE vods ADD COLUMN thumb TEXT;";
/// v8: for a file on this computer (see `local`), where it is.
const MIGRATE_V8: &str = "ALTER TABLE vods ADD COLUMN source_path TEXT;";
/// v9: chat replays (see `chat`), searchable like the transcript, and whether
/// each VOD's has been fetched.
const MIGRATE_V9: &str = "
ALTER TABLE vods ADD COLUMN chat TEXT;
ALTER TABLE vods ADD COLUMN chat_error TEXT;
CREATE TABLE chat (
    id INTEGER PRIMARY KEY,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    time REAL NOT NULL,
    author TEXT NOT NULL,
    color TEXT,
    text TEXT NOT NULL,
    parts TEXT NOT NULL
);
CREATE INDEX chat_by_vod ON chat (vod_id, time);
CREATE VIRTUAL TABLE chat_fts USING fts5 (
    text, content = 'chat', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER chat_ai AFTER INSERT ON chat BEGIN
    INSERT INTO chat_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER chat_ad AFTER DELETE ON chat BEGIN
    INSERT INTO chat_fts (chat_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
INSERT INTO chat_fts (chat_fts, rank) VALUES ('secure-delete', 1);";
/// v10: what each chat message is (a sub, a gift, a tip, or just a message;
/// see `chat::Kind`), and how much. Chat fetched before has neither, so it's
/// fetched again.
const MIGRATE_V10: &str = "
ALTER TABLE chat ADD COLUMN kind TEXT NOT NULL DEFAULT 'message';
ALTER TABLE chat ADD COLUMN amount REAL;
UPDATE vods SET chat = NULL WHERE chat = 'done';";
/// v11: chat saved as it's fetched: where an unfinished fetch got to (see
/// `chat::ChatStore`), and when a message's event happened, if not when it was sent.
const MIGRATE_V11: &str = "
ALTER TABLE vods ADD COLUMN chat_resume REAL;
ALTER TABLE chat ADD COLUMN event_time REAL;";
/// v12: a VOD the user stopped says "Stopped", as the app has written since
/// 0.1.0's "Canceled" (the app shows either as stopped, not failed).
const MIGRATE_V12: &str = "
UPDATE vods SET error = 'Stopped' WHERE status = 'error' AND error = 'Canceled';";
/// v13: the search indexes stop rewriting each deleted row's entries as it's
/// deleted ("secure-delete", 25 times slower: 6.2 s for a 127k-message chat);
/// instead, `tidy_index` rewrites an index without them once a VOD's rows are
/// gone (0.7 s for a million messages, a part at a time), so deleted words
/// still don't stay in the file.
const MIGRATE_V13: &str = "
INSERT INTO segments_fts (segments_fts, rank) VALUES ('secure-delete', 0);
INSERT INTO chat_fts (chat_fts, rank) VALUES ('secure-delete', 0);";
/// v14: a deleted VOD's id is never given to a new one, so work still running
/// for the deleted VOD (its chat or thumbnail being fetched) can't land on the
/// new one. `vod_ids` holds the next id; `add_vod` takes it, and the trigger
/// moves it past any id inserted another way.
const MIGRATE_V14: &str = "
CREATE TABLE vod_ids (next INTEGER NOT NULL);
INSERT INTO vod_ids SELECT coalesce(max(id), 0) + 1 FROM vods;
CREATE TRIGGER vods_ids AFTER INSERT ON vods BEGIN
    UPDATE vod_ids SET next = max(next, NEW.id + 1);
END;";
/// v15: a chat is fetched in slices at once (`chat::in_slices`), so an
/// unfinished fetch records where each slice got to, as a JSON array.
/// `chat_resume` (one position) is no fetch's any more: a fetch an older
/// version left unfinished starts over, and so does one an older version
/// touched since (`chat_slices`). Set, it now says that words of the VOD's old
/// chat may still be in the search index (`note_old_chat`).
const MIGRATE_V15: &str = "ALTER TABLE vods ADD COLUMN chat_slices TEXT;";
/// v16: the video kept to play here, for sites other than YouTube, Twitch and
/// Kick (`Home::media`).
const MIGRATE_V16: &str = "ALTER TABLE vods ADD COLUMN media_path TEXT;";
/// v17: clips, ranges of a VOD made into video files of their own (`clips`).
const MIGRATE_V17: &str = "
CREATE TABLE clips (
    id INTEGER PRIMARY KEY,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL,
    title TEXT NOT NULL,
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'waiting',
    file_path TEXT,
    error TEXT,
    shown INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX clips_by_vod ON clips (vod_id, position);";
/// v18: marks on a VOD's timeline. A "cut" is a point between two frames,
/// splitting the VOD into stretches that can each become a clip; `end`,
/// `text` and `source` leave room for marks of other kinds.
const MIGRATE_V18: &str = "
CREATE TABLE marks (
    id INTEGER PRIMARY KEY,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    start REAL NOT NULL,
    end REAL,
    text TEXT,
    source TEXT NOT NULL DEFAULT 'user',
    created_at INTEGER NOT NULL
);
CREATE INDEX marks_by_vod ON marks (vod_id, start);";
/// v19: edits, each one video made of stretches of clips, one after another
/// (`crate::edits`). `version` counts changes, and `rendered_version` is the
/// one the rendered file is of.
const MIGRATE_V19: &str = "
CREATE TABLE edits (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    position INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    version INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'waiting',
    file_path TEXT,
    error TEXT,
    rendered_version INTEGER
);
CREATE TABLE edit_pieces (
    id INTEGER PRIMARY KEY,
    edit_id INTEGER NOT NULL REFERENCES edits (id) ON DELETE CASCADE,
    clip_id INTEGER NOT NULL REFERENCES clips (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    start REAL NOT NULL,
    end REAL NOT NULL,
    struck TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX edit_pieces_by_edit ON edit_pieces (edit_id, position);
CREATE INDEX edit_pieces_by_clip ON edit_pieces (clip_id);";
/// v20: an edit's pieces are their own stretches of VODs, with a title,
/// rather than of clips (so one can change without another); clips record
/// whether their file was dragged out of the app (`handed_out`), as then it's
/// another app's to keep.
const MIGRATE_V20: &str = "
CREATE TABLE pieces (
    id INTEGER PRIMARY KEY,
    edit_id INTEGER NOT NULL REFERENCES edits (id) ON DELETE CASCADE,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    start REAL NOT NULL,
    end REAL NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    struck TEXT NOT NULL DEFAULT '[]'
);
INSERT INTO pieces (id, edit_id, vod_id, position, start, end, title, struck)
    SELECT p.id, p.edit_id, c.vod_id, p.position, max(p.start, c.start), min(p.end, c.end), c.title, p.struck
    FROM edit_pieces p JOIN clips c ON c.id = p.clip_id;
DROP TABLE edit_pieces;
ALTER TABLE pieces RENAME TO edit_pieces;
CREATE INDEX edit_pieces_by_edit ON edit_pieces (edit_id, position);
ALTER TABLE clips ADD COLUMN handed_out INTEGER NOT NULL DEFAULT 0;";

/// v21: edits record whether their rendered video was dragged out of the app
/// (`handed_out`), as clips do: a render to a new name then leaves it be.
const MIGRATE_V21: &str = "ALTER TABLE edits ADD COLUMN handed_out INTEGER NOT NULL DEFAULT 0;";

/// Flicks in a second (`crate::time::PER_SECOND`), for the migration's SQL.
pub(crate) const FLICKS: &str = "705600000";

/// v22: the clip model (`crate::edits`). `clips` holds every document: a
/// VOD's own clip over the whole VOD (`whole_of`, with the VOD's place in
/// the library's list, which `vods.position` held), the edits (listed,
/// `position`), and the clip bar's clips, now snippets hanging off their
/// VOD's clip (`bar_of`). `items` holds their pieces (and groups, later),
/// with times in flicks; the struck stretches, JSON seconds till now, are
/// put in flicks by `Db::open` in the same transaction. Marks belong to a
/// clip (the VOD's own, for those made so far) and keep the VOD moment
/// they're at. Clips keep their ids (their pictures are named by them);
/// VODs' clips and edits get ids above them. VODs get their frame rate.
const MIGRATE_V22: &str = "
ALTER TABLE clips RENAME TO clips_old;
CREATE TABLE clips (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    revision INTEGER NOT NULL DEFAULT 0,
    fps_num INTEGER,
    fps_den INTEGER,
    position INTEGER,
    bar_of INTEGER REFERENCES clips (id) ON DELETE CASCADE,
    bar_position INTEGER,
    whole_of INTEGER REFERENCES vods (id) ON DELETE CASCADE,
    shown INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'waiting',
    file_path TEXT,
    error TEXT,
    rendered_revision INTEGER,
    handed_out INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX clips_bar ON clips (bar_of, bar_position);
CREATE UNIQUE INDEX clips_whole ON clips (whole_of) WHERE whole_of IS NOT NULL;
INSERT INTO clips (id, title, created_at, bar_position, shown, status, file_path, error, handed_out)
    SELECT id, title, created_at, position, shown, status, file_path, error, handed_out FROM clips_old;
INSERT INTO clips (id, title, created_at, position, whole_of)
    SELECT (SELECT coalesce(max(id), 0) FROM clips_old) + id, title, added_at, position, id FROM vods;
UPDATE clips SET bar_of = (SELECT t.id FROM clips t JOIN clips_old o ON t.whole_of = o.vod_id WHERE o.id = clips.id)
    WHERE id IN (SELECT id FROM clips_old);
INSERT INTO clips (id, title, created_at, position, revision, status, file_path, error, rendered_revision, handed_out)
    SELECT (SELECT coalesce(max(id), 0) FROM clips_old) + (SELECT coalesce(max(id), 0) FROM vods) + id,
           title, created_at, position, version, status, file_path, error, rendered_version, handed_out
    FROM edits;
CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    clip_id INTEGER NOT NULL REFERENCES clips (id) ON DELETE CASCADE,
    parent INTEGER REFERENCES items (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    kind TEXT NOT NULL,
    vod_id INTEGER REFERENCES vods (id) ON DELETE CASCADE,
    start INTEGER,
    end INTEGER,
    struck TEXT NOT NULL DEFAULT '[]',
    title TEXT NOT NULL DEFAULT '',
    origin INTEGER,
    fps_num INTEGER,
    fps_den INTEGER
);
CREATE INDEX items_by_clip ON items (clip_id, parent, position);
CREATE INDEX items_by_vod ON items (vod_id);
INSERT INTO items (id, clip_id, position, kind, vod_id, start, end, struck, title)
    SELECT p.id, (SELECT coalesce(max(id), 0) FROM clips_old) + (SELECT coalesce(max(id), 0) FROM vods) + p.edit_id,
           p.position, 'piece', p.vod_id, CAST(round(p.start * FLICKS) AS INTEGER), CAST(round(p.end * FLICKS) AS INTEGER),
           p.struck, p.title
    FROM edit_pieces p;
INSERT INTO items (clip_id, position, kind, vod_id, start, end, title)
    SELECT id, 0, 'piece', vod_id, CAST(round(start * FLICKS) AS INTEGER), CAST(round(end * FLICKS) AS INTEGER), title
    FROM clips_old;
INSERT INTO items (clip_id, position, kind, vod_id, start, end)
    SELECT id, 0, 'piece', whole_of, 0, NULL FROM clips WHERE whole_of IS NOT NULL;
ALTER TABLE marks RENAME TO marks_old;
CREATE TABLE marks (
    id INTEGER PRIMARY KEY,
    clip_id INTEGER NOT NULL REFERENCES clips (id) ON DELETE CASCADE,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL,
    text TEXT,
    source TEXT NOT NULL DEFAULT 'user',
    created_at INTEGER NOT NULL
);
CREATE INDEX marks_by_clip ON marks (clip_id, at);
INSERT INTO marks (id, clip_id, vod_id, kind, at, text, source, created_at)
    SELECT m.id, c.id, m.vod_id, m.kind, CAST(round(m.start * FLICKS) AS INTEGER), m.text, m.source, m.created_at
    FROM marks_old m JOIN clips c ON c.whole_of = m.vod_id;
DROP TABLE marks_old;
DROP TABLE edit_pieces;
DROP TABLE edits;
DROP TABLE clips_old;
ALTER TABLE vods DROP COLUMN position;
ALTER TABLE vods ADD COLUMN fps_num INTEGER;
ALTER TABLE vods ADD COLUMN fps_den INTEGER;
CREATE VIEW vod_order AS SELECT whole_of AS vod_id, position FROM clips WHERE whole_of IS NOT NULL;";

/// Version 23: what's been rendered of a clip (its status, file, error, the
/// revision it's of, and whether its file was dragged out) is kept apart
/// from the clip: it's what was made from the document, not part of it, and
/// writing it changes no revision.
const MIGRATE_V23: &str = "
CREATE TABLE renders (
    clip_id INTEGER PRIMARY KEY REFERENCES clips (id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'waiting',
    file_path TEXT,
    error TEXT,
    revision INTEGER,
    handed_out INTEGER NOT NULL DEFAULT 0
);
INSERT INTO renders (clip_id, status, file_path, error, revision, handed_out)
    SELECT id, status, file_path, error, rendered_revision, handed_out FROM clips;
ALTER TABLE clips DROP COLUMN status;
ALTER TABLE clips DROP COLUMN file_path;
ALTER TABLE clips DROP COLUMN error;
ALTER TABLE clips DROP COLUMN rendered_revision;
ALTER TABLE clips DROP COLUMN handed_out;";

/// Version 25: a source can be gone (`gone`): its files, transcript and
/// chat erased while clips still have pieces of it, which are holes.
const MIGRATE_V25: &str = "ALTER TABLE vods ADD COLUMN gone INTEGER NOT NULL DEFAULT 0;";

/// Version 26: what a clip's rendered file was made of (`Db::made_of`: its
/// title, what plays and its chapters), so a change that leaves those as
/// they were (a highlight, a cut) doesn't leave it out of date.
const MIGRATE_V26: &str = "ALTER TABLE renders ADD COLUMN made_of TEXT;";

/// Version 27: transcription by stretches (`stretches.rs`). A `done` row is
/// a transcribed range, any other a request, `reached` how far it has
/// written lines; `audio` a section downloaded for it alone. Each VOD's
/// transcription so far becomes stretches: a finished one, done from 0 to
/// the end; one under way, waiting, paused or failed, a request for all of
/// it in that state (queued ones were added when adding meant
/// transcribing); a stopped one, done as far as its lines go, or nothing.
/// The VOD's own status, progress, error and model stay, unread.
const MIGRATE_V27: &str = "
CREATE TABLE stretches (
    id INTEGER PRIMARY KEY,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL,
    status TEXT NOT NULL,
    progress REAL NOT NULL DEFAULT 0,
    reached REAL,
    error TEXT,
    model TEXT,
    note TEXT,
    audio TEXT
);
CREATE INDEX stretches_by_vod ON stretches (vod_id, start);
INSERT INTO stretches (vod_id, start, end, status, progress, model)
    SELECT id, 0, NULL, 'done', 1, model FROM vods WHERE status = 'done' ORDER BY id;
INSERT INTO stretches (vod_id, start, end, status, progress, reached, error, model)
    SELECT id, 0, NULL, status, progress, (SELECT max(end) FROM segments WHERE segments.vod_id = vods.id), error, model
    FROM vods
    WHERE status IN ('queued', 'downloading', 'ready', 'transcribing', 'paused')
       OR (status = 'error' AND error IS NOT 'Stopped')
    ORDER BY id;
INSERT INTO stretches (vod_id, start, end, status, progress, model)
    SELECT id, 0, (SELECT max(end) FROM segments WHERE segments.vod_id = vods.id), 'done', 1, model FROM vods
    WHERE status = 'error' AND error IS 'Stopped' AND EXISTS (SELECT 1 FROM segments WHERE segments.vod_id = vods.id)
    ORDER BY id;";

/// Version 28: search by who and by the rarest word (`search.rs`). Chat's
/// authors indexed, any case, for `from:` and its suggestions; the search
/// indexes' word counts readable as tables, to pick the word a search looks
/// up first. Nothing to fill: the counts are read from the indexes as asked.
const MIGRATE_V28: &str = "
CREATE INDEX chat_by_author ON chat (author COLLATE NOCASE, vod_id);
CREATE VIRTUAL TABLE segments_vocab USING fts5vocab (segments_fts, 'row');
CREATE VIRTUAL TABLE chat_vocab USING fts5vocab (chat_fts, 'row');";

/// Version 29: annotations imported from a file (`annotations.rs`). A
/// highlight's end, its kind (`category`: funny, hype…) and why it's one
/// (`note`), on its mark; who says a line (`speaker`), on the line; a VOD's
/// cast and what it does when (`activity`), each read whole, as JSON in a row
/// of the VOD's own.
const MIGRATE_V29: &str = "
ALTER TABLE marks ADD COLUMN end_at INTEGER;
ALTER TABLE marks ADD COLUMN category TEXT;
ALTER TABLE marks ADD COLUMN note TEXT;
ALTER TABLE segments ADD COLUMN speaker TEXT;
CREATE TABLE vod_annotations (
    vod_id INTEGER PRIMARY KEY REFERENCES vods (id) ON DELETE CASCADE,
    cast_members TEXT NOT NULL,
    activity TEXT NOT NULL,
    produced TEXT,
    imported_at INTEGER NOT NULL
);";

/// Version 30: who is in an imported highlight (`people`: its cast's names,
/// as a JSON array), on its mark.
const MIGRATE_V30: &str = "
ALTER TABLE marks ADD COLUMN people TEXT;";

/// Version 31: what an imported chapter is about, as one emoji (`icon`), on its mark.
const MIGRATE_V31: &str = "
ALTER TABLE marks ADD COLUMN icon TEXT;";

/// Version 32: whether annotations are published for a VOD
/// (`annotations`: none or available; unknown until asked), the published
/// file's version as last seen (its ETag or Last-Modified), and the version
/// the VOD last brought in from there, to tell an update from what it has.
const MIGRATE_V32: &str = "
ALTER TABLE vods ADD COLUMN annotations TEXT;
ALTER TABLE vods ADD COLUMN annotations_version TEXT;
ALTER TABLE vods ADD COLUMN annotations_imported TEXT;";

/// Version 33: when a VOD started (`started_at`), as an RFC 3339 time in UTC
/// to the second, so VODs of one moment from different streams line up. The
/// best known, in this order: from its chat (`set_chat_start`: each message's
/// time sent less its time into the VOD, the median; to the second), else
/// from the site's own metadata when it was added (`VodInfo::started_at`:
/// when the site made the video, which can be tens of seconds off the first
/// frame), else an annotations file's `recorded_at` (`set_start_if_unknown`).
/// A chat always replaces the others; the others never replace anything.
/// Null when nothing says.
const MIGRATE_V33: &str = "
ALTER TABLE vods ADD COLUMN started_at TEXT;";

/// Version 34: an import's other points of view (`povs`: other streamers'
/// VODs that ran alongside, annotations.rs `Pov`, as a JSON array), on the
/// VOD's annotations row. Null for an import from before: none known.
const MIGRATE_V34: &str = "
ALTER TABLE vod_annotations ADD COLUMN povs TEXT;";

/// Version 35: which of an import's chapters or highlights a mark was brought
/// in as (`imported_as`: its kind and start in the file), kept when the user
/// changes it, so the next import doesn't add that one again beside theirs.
/// Null for the user's own marks and for marks imported before. A mark
/// imported before it and then changed can't be told from the user's own, so
/// the next import adds the file's copy beside it once; only dev builds
/// imported before V35, so no released library has such marks.
const MIGRATE_V35: &str = "
ALTER TABLE marks ADD COLUMN imported_as TEXT;";

/// Version 36: a kept stretch (a source realized from a VOD, `add_realized`)
/// was copied without who speaks each line and what each chat message is (a
/// sub, a gift, a tip), how much and when it happened. Where the VOD it was
/// kept from is still in the library (keeping a later stretch failed, so the
/// VOD stayed), those come back from its rows; where the VOD is gone, so are
/// they. A kept stretch's `platform_id` is `<vod>:<start>-<end>:<when>`.
const MIGRATE_V36: &str = "
CREATE TEMP TABLE kept AS
    SELECT id, CAST(substr(platform_id, 1, instr(platform_id, ':') - 1) AS INTEGER) AS vod_id,
           CAST(substr(span, 1, instr(span, '-') - 1) AS REAL) AS start,
           CAST(substr(span, instr(span, '-') + 1) AS REAL) AS end
    FROM (SELECT id, platform_id,
                 substr(platform_id, instr(platform_id, ':') + 1,
                        instr(substr(platform_id, instr(platform_id, ':') + 1), ':') - 1) AS span
          FROM vods WHERE platform = 'realized');
UPDATE segments SET speaker = (
    SELECT o.speaker FROM kept JOIN segments AS o ON o.vod_id = kept.vod_id
    WHERE kept.id = segments.vod_id AND o.speaker IS NOT NULL AND o.end > kept.start AND o.start < kept.end
      AND abs(max(o.start - kept.start, 0) - segments.start) < 0.000001
      AND abs(min(o.end - kept.start, kept.end - kept.start) - segments.end) < 0.000001
    ORDER BY o.start LIMIT 1)
WHERE speaker IS NULL AND vod_id IN (SELECT id FROM kept);
UPDATE chat SET (kind, amount, event_time) = (
    SELECT o.kind, o.amount, o.event_time - kept.start FROM kept JOIN chat AS o ON o.vod_id = kept.vod_id
    WHERE kept.id = chat.vod_id AND o.kind <> 'message' AND o.author = chat.author AND o.text = chat.text
      AND abs(o.time - kept.start - chat.time) < 0.000001
    ORDER BY o.id LIMIT 1)
WHERE kind = 'message' AND vod_id IN (SELECT id FROM kept) AND EXISTS (
    SELECT 1 FROM kept JOIN chat AS o ON o.vod_id = kept.vod_id
    WHERE kept.id = chat.vod_id AND o.kind <> 'message' AND o.author = chat.author AND o.text = chat.text
      AND abs(o.time - kept.start - chat.time) < 0.000001);
DROP TABLE kept;";

/// Version 37: the channel's login or handle as the site gave it
/// (`channel_login`, `VodInfo::channel_login`), beside its display name
/// (`channel`), which can differ. Null for a VOD added before: unknown.
const MIGRATE_V37: &str = "
ALTER TABLE vods ADD COLUMN channel_login TEXT;";

/// Version 38: the contexts an import names (`contexts`: annotations.rs
/// `Annotations::contexts`, as a JSON array), on the VOD's annotations row,
/// which say which sections of a streamer card show. Null for an import from
/// before: none known.
/// Version 40: the channel's page as the site gave it (`channel_url`,
/// `VodInfo::channel_url`), for a site whose channels' addresses can't be
/// built from a login. Kept on the row because the info it comes from is
/// removed with the VOD's work files once it's transcribed. Null for a VOD
/// added before, filled from its info where that is still kept
/// (`pipeline::fill_channels`).
const MIGRATE_V40: &str = "
ALTER TABLE vods ADD COLUMN channel_url TEXT;";

const MIGRATE_V38: &str = "
ALTER TABLE vod_annotations ADD COLUMN contexts TEXT;";

/// Version 41: the codec and quality a clip's (or edit's) file was made
/// with (`Clip::encoding`, as JSON), so a change of either in Settings makes
/// it again as a change of format does. Null for a file made before: known
/// only by its extension.
const MIGRATE_V41: &str = "
ALTER TABLE renders ADD COLUMN encoding TEXT;";

/// The last make of each clip deleted while the library is open
/// (`Db::delete_clip`): undo, whose history lasts as long, may bring one back
/// under its id (`Db::bring_back_bar_clip`), and its next make goes past it,
/// so no make is ever at a path an earlier one had (`Paths::clip_make`). A
/// temporary table: the connection's own, gone when it closes.
const GONE_MAKES: &str = "CREATE TEMP TABLE gone_makes (id INTEGER PRIMARY KEY, make INTEGER NOT NULL);";

/// The clips deleted while the library is open that are kept, off their bar
/// and with their files, for an undo or a redo that brings them back
/// (`Db::hold_clip`). A temporary table, as `GONE_MAKES`: at the next start
/// there's no undo, and they go (`Db::forget_hidden_clips`). The reader's own
/// (`Db::open_reader`) is empty: whether one is held is asked of the library
/// itself.
const HELD_CLIPS: &str = "CREATE TEMP TABLE held_clips (id INTEGER PRIMARY KEY);";

/// Version 42: a deleted clip's id is never given to a new one, as a VOD's
/// isn't (v14), so what still holds it (an undo step, the clipboard, the
/// page, the clip's picture and files, all named by it) can't reach the new
/// clip. Edits and VODs' own clips are rows of `clips` too, and a render is
/// keyed by its clip, so the one counter covers them all. `clip_ids` holds
/// the next id; `Db::new_clip` takes it, and the trigger moves it past any id
/// inserted another way (an older version's, after a downgrade).
const MIGRATE_V42: &str = "
CREATE TABLE clip_ids (next INTEGER NOT NULL);
INSERT INTO clip_ids SELECT coalesce(max(id), 0) + 1 FROM clips;
CREATE TRIGGER clips_ids AFTER INSERT ON clips BEGIN
    UPDATE clip_ids SET next = max(next, NEW.id + 1);
END;";

/// Version 43: which make of a clip (or edit) its file is (`Paths::clip_make`):
/// each make writes a file of its own. Null for one made before, at the path
/// its id alone builds, which it keeps; so nothing is moved.
const MIGRATE_V43: &str = "
ALTER TABLE renders ADD COLUMN make INTEGER;";

/// Version 44: the stretches' `note` (v27) goes; nothing ever read or wrote
/// it. A version before this one opened on the library reads and writes the
/// stretches by their columns' names, none of them `note`.
const MIGRATE_V44: &str = "
ALTER TABLE stretches DROP COLUMN note;";

/// Version 45: the height a VOD's whole video was asked to download at
/// ("Keep video"), while that download is waiting or under way: set when
/// it's asked for, cleared when it's done, stopped or failed. A quit stops
/// the library's writes first, so it stays, and the next start carries the
/// download on at that height (`Db::wanted_videos`). Null for a VOD from
/// before: nothing was asked that a start could know of.
const MIGRATE_V45: &str = "
ALTER TABLE vods ADD COLUMN video_height INTEGER;";

/// Version 46: no piece has stretches struck out of it. Each one (0.4.x
/// struck lines; splits, pastes and clips of an edit carried them on) is
/// taken out as Delete takes a stretch out, by `struck_to_splits`, which
/// `Db::open` runs right after this. Nothing reads `items.struck` from here
/// on. The column is kept, always `[]`, only so that 0.7.3 (which reads it,
/// as 0.5.0 on did) can still open a library this version has opened; it is
/// to be dropped after 0.7.5.
const MIGRATE_V46: &str = "-- struck_to_splits";

/// Version 47: when each job was asked for (`asked.rs`), so the queues
/// carry on after a quit in the order they were asked: one counter across
/// every queue, so jobs of two queues compare too. Filled by nothing: a
/// start writes a place for each unfinished job that has none, after those
/// that have one, in the order it always had (`Db::in_asked_order`), which
/// is also how jobs an older version asked come back. An older version
/// never reads it.
const MIGRATE_V47: &str = "
CREATE TABLE asked (queue TEXT NOT NULL, job INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (queue, job));
CREATE INDEX asked_order ON asked (queue, at);";

/// Version 48: the transcribed lines of kept stretches (`add_realized`) are
/// as they'd be kept now, the spaces between their words back and a line not
/// said in its stretch gone, by `kept_lines`, which `Db::open` runs right
/// after this.
const MIGRATE_V48: &str = "-- kept_lines";

/// v49: which whole video among the kept ones is a VOD's while the VOD
/// doesn't say it has it (`VideoLeft`): the extension of one being deleted,
/// written as its record is cleared, so a deletion that didn't finish still
/// knows its file; or `*` while its video downloads, written before the
/// download begins, when no file had the name, and `*mp4`, its extension
/// after it, before it's put in its place. Any other file named as the VOD's
/// would be isn't the app's (`pipeline::own_media`). None for what an older
/// version left. An older version never reads it.
const MIGRATE_V49: &str = "ALTER TABLE vods ADD COLUMN video_left TEXT;";

/// Version 50: the copies of its VODs' chapters and highlights removed from
/// a clip, each as it was, so that they don't come again with more of the
/// VOD's footage and can be put back (`Db::put_back_removed`). A table of its
/// own, with the columns of `marks`: an older version never reads it, and to
/// it a mark removed is one deleted, as it was before.
const MIGRATE_V50: &str = "
CREATE TABLE removed_marks (
    id INTEGER PRIMARY KEY,
    clip_id INTEGER NOT NULL REFERENCES clips (id) ON DELETE CASCADE,
    vod_id INTEGER NOT NULL REFERENCES vods (id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL,
    text TEXT,
    source TEXT NOT NULL DEFAULT 'user',
    created_at INTEGER NOT NULL,
    end_at INTEGER,
    category TEXT,
    note TEXT,
    people TEXT,
    icon TEXT,
    imported_as TEXT
);
CREATE INDEX removed_marks_by_clip ON removed_marks (clip_id, at);";

/// Version 51: the stretches of a VOD its site has muted (`twitch::muted`),
/// as last asked: JSON, `[[from, to], …]` in seconds. Null for one with none,
/// or never asked (a VOD from before is asked again with Refresh details or
/// its next download). An older version never reads it.
const MIGRATE_V51: &str = "
ALTER TABLE vods ADD COLUMN muted TEXT;";

/// Version 52: which listed clip a request was asked from (`stretches.rs`),
/// so taking a VOD out of the list ends only the transcriptions started from
/// it: an edit's id (or, for a clip on a VOD's clip bar that holds another
/// VOD too, that bar's VOD's own clip), or null for one asked from its VOD,
/// as every one before this was. No foreign key: a version before this one
/// may delete the edit, and its request is then ended, its lines kept, at
/// the next start (`Db::orphaned_requests`), where a cascade would drop what
/// it had transcribed. Such a version reads and writes the stretches by
/// their other columns' names, so what it asks is the VOD's; it runs an
/// edit's request of a listed VOD as the VOD's, and one of a removed VOD
/// waits (0.7.3) or is ended at its start, its lines kept (0.7.4).
const MIGRATE_V52: &str = "
ALTER TABLE stretches ADD COLUMN asked_by INTEGER;";

/// `MIGRATE_FOLDERS`' place among `MIGRATIONS`, counted from 1: the format
/// of a library that has had it, and the mark it leaves.
macro_rules! folders_format {
    () => {
        53
    };
}
#[cfg(test)]
pub(crate) const FOLDERS_FORMAT: usize = folders_format!();

/// Which folder of the library's a VOD's files are in, and a clip's or an
/// edit's (`homes`): each one added from here on has its own, or its bar's.
/// Null, as every row there is stays: the folders all share, where its files
/// are and where a version from before 0.7.5 puts those of what it adds.
///
/// A version that doesn't know it looks for every file in the shared
/// folders: it would show what's in the others as gone, and a VOD removed
/// there would leave its files. So the library is marked as one it isn't to
/// open (`newer`, "The mark"), which versions before 0.7.4 don't look at.
/// The copy made before this is the only way back to any of them, and stays
/// (`copy_named`).
///
/// For those, a trigger, which SQLite runs whatever version deletes the row:
/// what a removed VOD had in a folder of its own is noted (`removed_vods`),
/// for the next start here to delete what's left of it
/// (`library::finish_removed`). No version could say later whose it was.
/// (`video_left` may have a `*` before its extension: `MIGRATE_V49`. A name
/// in the shared folder, `VideoLeft::Moved`, is read as no extension.) Not
/// for clips: a version before 0.7.4 takes one whose file it doesn't find
/// off its bar unasked, and that file isn't to be deleted.
const MIGRATE_FOLDERS: &str = concat!(
    "PRAGMA application_id = ",
    folders_format!(),
    ";
ALTER TABLE vods ADD COLUMN folder TEXT;
ALTER TABLE clips ADD COLUMN folder TEXT;
CREATE TABLE removed_vods (
    id INTEGER PRIMARY KEY,
    folder TEXT NOT NULL,
    video_ext TEXT,
    received_ext TEXT
);
CREATE TRIGGER vods_removed AFTER DELETE ON vods WHEN OLD.folder IS NOT NULL BEGIN
    INSERT OR REPLACE INTO removed_vods (id, folder, video_ext, received_ext)
        VALUES (OLD.id, OLD.folder, coalesce(OLD.video_ext, ltrim(OLD.video_left, '*')), OLD.received_ext);
END;"
);

/// Version 54: what another app has of a VOD's whole video (`given::Given`):
/// `*` for a name of the one it has, `-` for names of one it had before only,
/// or the extension of the app's file itself, where none could be named. None
/// where no app ever took any, and for all an older version left, which gave
/// none out. An older version never reads it: deleting the video there leaves
/// its names. One that removes the VOD has the file itself left all the same:
/// it isn't noted for this one to delete (`vods_removed`, as `MIGRATE_FOLDERS`
/// made it, with that).
const MIGRATE_V54: &str = "
ALTER TABLE vods ADD COLUMN video_given TEXT;
DROP TRIGGER vods_removed;
CREATE TRIGGER vods_removed AFTER DELETE ON vods WHEN OLD.folder IS NOT NULL BEGIN
    INSERT OR REPLACE INTO removed_vods (id, folder, video_ext, received_ext)
        VALUES (OLD.id, OLD.folder,
            nullif(coalesce(OLD.video_ext, ltrim(OLD.video_left, '*')), OLD.video_given),
            nullif(OLD.received_ext, OLD.video_given));
END;";

/// Version 55: a Kick chat reads in the order it was written. Kick says only the
/// second a message was sent in, and a chat was saved newest first, so those
/// of one second, which had its time, read backwards: each second's are put
/// at even steps through it, as they're fetched now (`chat::in_their_seconds`),
/// the last saved first. Left as they are: a chat fetched so already (0.7.4's),
/// as its messages have a time each; a VOD's with annotations, whose chat may
/// be the import's; and kept stretches' (`add_realized`), which don't say what
/// site they're of.
const MIGRATE_V55: &str = "
UPDATE chat SET time = time + spread.step FROM (
    SELECT chat.id, (row_number() OVER (PARTITION BY vod_id, time ORDER BY chat.id DESC) - 1.0)
        / count(*) OVER (PARTITION BY vod_id, time) AS step
    FROM chat JOIN vods ON vods.id = chat.vod_id
    WHERE vods.platform = 'kick' AND vod_id NOT IN (SELECT vod_id FROM vod_annotations)
) AS spread WHERE chat.id = spread.id AND spread.step > 0;";

/// Version 39: no path to a file of the library's own is read from the
/// library; each is built from its kind and its row's id (`Paths`), and the
/// row keeps what can't be derived: the extension, which says too that the
/// file is there. Only a VOD's file on this computer, outside the library,
/// keeps its path (`source_path`). The old columns still get the full path
/// written beside the extension, for 0.7.1 opened on this library, and
/// `library::settle` moves what they record that isn't where it's built.
const MIGRATE_BUILT_PATHS: &str = "
ALTER TABLE vods ADD COLUMN video_ext TEXT;
ALTER TABLE vods ADD COLUMN audio_ext TEXT;
ALTER TABLE vods ADD COLUMN received_ext TEXT;
ALTER TABLE stretches ADD COLUMN audio_ext TEXT;
ALTER TABLE renders ADD COLUMN file_ext TEXT;";

/// Version 24: each VOD (a source) counts the pieces of clips that use it,
/// its own clip's included, kept by triggers in the transaction of every
/// change to `items` (cascades too). A source at zero is unused: no entry
/// lists it and no clip holds any of it.
const MIGRATE_V24: &str = "
ALTER TABLE vods ADD COLUMN pieces INTEGER NOT NULL DEFAULT 0;
UPDATE vods SET pieces = (SELECT count(*) FROM items WHERE items.vod_id = vods.id);
CREATE TRIGGER items_counted AFTER INSERT ON items WHEN NEW.vod_id IS NOT NULL BEGIN
    UPDATE vods SET pieces = pieces + 1 WHERE id = NEW.vod_id;
END;
CREATE TRIGGER items_uncounted AFTER DELETE ON items WHEN OLD.vod_id IS NOT NULL BEGIN
    UPDATE vods SET pieces = pieces - 1 WHERE id = OLD.vod_id;
END;
CREATE TRIGGER items_recounted AFTER UPDATE OF vod_id ON items WHEN OLD.vod_id IS NOT NEW.vod_id BEGIN
    UPDATE vods SET pieces = pieces - 1 WHERE id = OLD.vod_id;
    UPDATE vods SET pieces = pieces + 1 WHERE id = NEW.vod_id;
END;";

/// The columns `vod_from_row` reads, by name, so adding a column can't shift the others.
/// Its stretches come as one JSON array (`stretches::from_json` reads it), for its status.
pub(crate) const VOD_COLUMNS: &str =
    "id, platform, platform_id, url, title, channel, channel_login, channel_url, duration, thumbnail, published, started_at, added_at,
     note, thumb, source_path, video_ext, received_ext, chat, chat_error, annotations, annotations_version, annotations_imported, muted,
     EXISTS (SELECT 1 FROM segments WHERE segments.vod_id = vods.id) AS has_segments,
     EXISTS (SELECT 1 FROM clips WHERE clips.whole_of = vods.id) AS listed,
     (SELECT json_group_array(json_array(s.id, s.vod_id, s.start, s.end, s.status, s.progress, s.reached, s.error, s.model))
      FROM stretches s WHERE s.vod_id = vods.id) AS stretches";

pub(crate) fn vod_from_row(r: &Row, files: &crate::Paths) -> rusqlite::Result<Vod> {
    let id: i64 = r.get("id")?;
    let video = ext_of(r.get("video_ext")?);
    let received = ext_of(r.get("received_ext")?);
    let source_path = match &received {
        Some(ext) => Some(files.source_received(id, ext).to_string_lossy().into_owned()),
        None => r.get("source_path")?,
    };
    // What plays here, by its file type.
    let played = source_path.clone().or_else(|| video.as_ref().map(|ext| format!("video.{ext}")));
    let duration: Option<f64> = r.get("duration")?;
    let thumb = thumb_of(r.get("thumb")?);
    // Sound alone in a video's file type, as browsers and calls record it. A
    // file whose length isn't known has no thumbnail either, picture or not.
    let no_picture = source_path.is_some() && duration.is_some() && thumb.as_deref() == Some("");
    let stretches = crate::stretches::from_json(&r.get::<_, String>("stretches")?)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into()))?;
    let shown = crate::stretches::summarize(&stretches, duration, r.get("has_segments")?);
    Ok(Vod {
        id,
        info: VodInfo {
            platform: r.get("platform")?,
            platform_id: r.get("platform_id")?,
            url: r.get("url")?,
            title: r.get("title")?,
            channel: r.get("channel")?,
            channel_login: r.get("channel_login")?,
            channel_url: r.get("channel_url")?,
            duration,
            thumbnail: r.get("thumbnail")?,
            published: r.get("published")?,
            started_at: r.get("started_at")?,
        },
        status: shown.status,
        progress: shown.progress,
        error: shown.error,
        stretch: shown.stretch,
        transcribed: shown.transcribed,
        waiting: shown.waiting,
        added_at: r.get("added_at")?,
        note: r.get("note")?,
        thumb,
        source_path,
        received: received.is_some(),
        media: video.is_some(),
        audio_only: no_picture
            || played
                .and_then(|p| crate::local::media_type(Path::new(&p)))
                .is_some_and(|mime| mime.starts_with("audio/")),
        outdated: shown.outdated,
        chat: ChatStatus::parse(r.get::<_, Option<String>>("chat")?.as_deref()),
        chat_error: r.get("chat_error")?,
        listed: r.get("listed")?,
        annotations: Availability::parse(r.get::<_, Option<String>>("annotations")?.as_deref()),
        // Versions as the file host names them (`same_version`), not as given.
        annotations_newer: match (
            r.get::<_, Option<String>>("annotations_version")?,
            r.get::<_, Option<String>>("annotations_imported")?,
        ) {
            (Some(seen), Some(imported)) => !crate::annotations_filter::same_version(&seen, &imported),
            _ => false,
        },
        partial: false,
        muted: r
            .get::<_, Option<String>>("muted")?
            .and_then(|muted| serde_json::from_str(&muted).ok())
            .unwrap_or_default(),
    })
}

/// Where a clip's file is.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClipStatus {
    /// To be made, once the VOD's video can be reached.
    Waiting,
    Cutting,
    Ready,
    Error,
}

impl ClipStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ClipStatus::Waiting => "waiting",
            ClipStatus::Cutting => "cutting",
            ClipStatus::Ready => "ready",
            ClipStatus::Error => "error",
        }
    }

    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "waiting" => ClipStatus::Waiting,
            "cutting" => ClipStatus::Cutting,
            "ready" => ClipStatus::Ready,
            _ => ClipStatus::Error,
        }
    }
}

/// A range of a VOD, kept as a video file of its own (`crate::clips`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: i64,
    pub vod_id: i64,
    pub start: f64,
    pub end: f64,
    pub title: String,
    pub status: ClipStatus,
    pub file_path: Option<String>,
    pub error: Option<String>,
    /// In the clip bar: saved there, rather than only dragged out of the window.
    pub shown: bool,
    /// The revision it's at (`Db::change`).
    pub revision: i64,
    /// The clip bar it's on: a VOD's, or an edit's.
    pub bar: Option<ClipBar>,
    /// How long it plays: all its pieces, of which `start`..`end` are the
    /// first one's.
    pub length: f64,
    /// What its file was made with (`set_made_as`); None if it isn't made, or
    /// was made before this was recorded.
    pub encoding: Option<ClipEncoding>,
    /// On a VOD's clip bar, whether it still plays just its stretch of that
    /// VOD: one piece of it, not in a group (as
    /// `edits::cut_whole`), not changed in the editor. A drag of the stretch
    /// from the VOD gives only such a clip (`Db::vod_clip_playing`).
    pub plain: bool,
}

/// Whose clip bar a clip is on.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ClipBar {
    Vod { id: i64 },
    Edit { id: i64 },
}

impl ClipBar {
    /// Whose bar a clip is on, from its `bar_of` and that clip's `whole_of`:
    /// a VOD's bar is its own clip's (`whole_of` set), an edit's the edit's.
    /// None for a listed clip (no `bar_of`).
    pub(crate) fn of(bar_of: Option<i64>, bar_whole_of: Option<i64>) -> Option<ClipBar> {
        match (bar_of, bar_whole_of) {
            (_, Some(vod)) => Some(ClipBar::Vod { id: vod }),
            (Some(edit), None) => Some(ClipBar::Edit { id: edit }),
            (None, None) => None,
        }
    }
}

/// A mark on a VOD's timeline: a cut (`kind` "cut", between two frames), a
/// chapter's start ("chapter": it runs to the next one) or a highlight
/// ("highlight", a moment), with its title or note.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: i64,
    pub vod_id: i64,
    pub kind: String,
    pub start: f64,
    pub text: Option<String>,
    #[serde(flatten)]
    pub detail: MarkDetail,
}

/// What a mark brings besides its kind, moment and text: an imported
/// highlight's end, kind, why and cast, an imported chapter's icon
/// (`annotations.rs`), and where it came from.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MarkDetail {
    /// A highlight's end, when it has one: in seconds of the timeline it's
    /// on, as the mark's start is.
    pub end: Option<f64>,
    /// A highlight's kind: funny, hype, drama…
    pub category: Option<String>,
    /// Why it's a highlight.
    pub note: Option<String>,
    /// Who is in a highlight: cast members' names (or aliases), as the import gave them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cast: Vec<String>,
    /// What a chapter is about, as one emoji.
    pub icon: Option<String>,
    /// "user" for a mark made here; "annotations" for one an import brought,
    /// which the next import replaces.
    pub source: String,
    /// Which of an import's chapters or highlights it was brought in as, kept
    /// after the user changes it (`MIGRATE_V35`); in another clip than the
    /// VOD's own, which of the VOD's it's a copy of (`mark_key`), kept so the
    /// clip has that one once (`Db::bring_marks`). The page has no use for it.
    #[serde(skip)]
    pub imported_as: Option<String>,
}

impl Default for MarkDetail {
    fn default() -> Self {
        Self {
            end: None,
            category: None,
            note: None,
            cast: Vec::new(),
            icon: None,
            source: USER_MARK.into(),
            imported_as: None,
        }
    }
}

/// Which of its VOD's marks a mark of `kind` at `at` is, as `imported_as`
/// holds it for an import's, and for one made before each had a key of its
/// own (`Db::add_mark`).
pub(crate) fn mark_key(kind: &str, at: Flicks) -> String {
    format!("{kind} {}", at.0)
}

/// Which of its VOD's marks row `m` of a clip's is a copy of (`mark_key`), in
/// SQL. One copied before copies kept it is of the VOD's of its kind at its
/// moment, if there's one; null for any other, and for a VOD's own without one.
pub(crate) const COPY_OF: &str = "coalesce(m.imported_as, (SELECT coalesce(v.imported_as, v.kind || ' ' || v.at)
    FROM clips w JOIN marks v ON v.clip_id = w.id
    WHERE w.whole_of = m.vod_id AND w.id != m.clip_id AND m.kind != 'cut' AND v.kind = m.kind AND v.at = m.at
    ORDER BY v.id LIMIT 1))";

/// The `source` of a mark made in the app.
pub const USER_MARK: &str = "user";

/// The columns of `marks` that `mark_detail` reads, in its order.
pub(crate) const MARK_DETAIL_COLUMNS: &str = "end_at, category, note, source, people, icon, imported_as";

/// Every column of `marks`, and of `removed_marks`, but the row's id: what
/// moves a mark from one to the other whole.
pub(crate) const MARK_COLUMNS: &str =
    "clip_id, vod_id, kind, at, text, source, created_at, end_at, category, note, people, icon, imported_as";

/// A mark's detail from row `r`, its `MARK_DETAIL_COLUMNS` from column `from`
/// on; its end in seconds of its VOD.
pub(crate) fn mark_detail(r: &rusqlite::Row, from: usize) -> rusqlite::Result<MarkDetail> {
    Ok(MarkDetail {
        end: r.get::<_, Option<i64>>(from)?.map(|f| Flicks(f).seconds()),
        category: r.get(from + 1)?,
        note: r.get(from + 2)?,
        source: r.get(from + 3)?,
        // A list the app wrote; one it can't read is no one.
        cast: r.get::<_, Option<String>>(from + 4)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
        icon: r.get(from + 5)?,
        imported_as: r.get(from + 6)?,
    })
}

/// A line of a VOD's transcript as the transcript view shows it: no word timings.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct TranscriptLine {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Who says it, when an import named them (a cast member's name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// Where a mark is: on a VOD's own timeline, or in an edit (its clip).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarkDoc {
    Vod(i64),
    Edit(i64),
}

/// A mark as `Db::mark_states` takes it and `Db::restore_marks` puts it back:
/// what it is, not which row it was (`edits::ids_put_back` finds that).
#[derive(Debug, Clone, PartialEq)]
pub struct MarkState {
    pub kind: String,
    pub start: f64,
    pub text: Option<String>,
    pub detail: MarkDetail,
}

/// A snippet's columns: the clip's, and its first piece's stretch.
pub(crate) const CLIP_COLUMNS: &str =
    "c.id, i.vod_id, i.start, i.end, c.title, r.status, r.file_ext, r.error, c.shown, c.revision,
     c.bar_of, (SELECT whole_of FROM clips b WHERE b.id = c.bar_of), r.file_path, r.encoding, r.make,
     coalesce((SELECT count(*) = 1 AND max(p.vod_id) IS (SELECT whole_of FROM clips b WHERE b.id = c.bar_of)
               FROM items p WHERE p.clip_id = c.id), 0)";
/// Joins a clip (`c`) to its first piece (`i`) and its render (`r`). The
/// first piece in timeline order, inside a group if its timeline starts with
/// one (a clip pasted or dropped at its start): a group has no stretch to read.
///
/// A piece's own pieces are looked up in its clip, as `items_by_clip` leads
/// with that: by their parent alone, SQLite read every piece in the library
/// for each clip. The CROSS JOIN keeps `walk` first, or it reads all of the
/// clip's pieces again for each of them.
pub(crate) const CLIP_JOIN: &str = "JOIN items i ON i.id = (
       WITH RECURSIVE walk(id, vod_id, path) AS (
         SELECT id, vod_id, printf('%010d.%015d', position, id) FROM items WHERE clip_id = c.id AND parent IS NULL
         UNION ALL
         SELECT t.id, t.vod_id, walk.path || '/' || printf('%010d.%015d', t.position, t.id)
         FROM walk CROSS JOIN items t ON t.clip_id = c.id AND t.parent = walk.id
       )
       SELECT id FROM walk WHERE vod_id IS NOT NULL ORDER BY path LIMIT 1)
     JOIN renders r ON r.clip_id = c.id";

pub(crate) fn clip_from_row(r: &Row, files: &crate::Paths) -> rusqlite::Result<Clip> {
    let id = r.get(0)?;
    let mut clip = Clip {
        id,
        vod_id: r.get(1)?,
        start: Flicks(r.get(2)?).seconds(),
        end: Flicks(r.get::<_, Option<i64>>(3)?.unwrap_or(0)).seconds(),
        title: r.get(4)?,
        status: ClipStatus::parse(&r.get::<_, String>(5)?),
        file_path: clip_file_of(files, id, r.get(6)?, r.get(14)?, r.get(12)?),
        error: r.get(7)?,
        shown: r.get(8)?,
        revision: r.get(9)?,
        bar: ClipBar::of(r.get(10)?, r.get(11)?),
        length: 0.0,
        encoding: r.get::<_, Option<String>>(13)?.and_then(|e| serde_json::from_str(&e).ok()),
        plain: r.get(15)?,
    };
    clip.length = clip.end - clip.start;
    Ok(clip)
}

/// The library's migrations, in the order `Db::open` runs them: migration n
/// brings the schema to version n + 1, and `user_version` is how many have
/// run. A test builds a library at any version from the first n
/// (`testkit::library::at_version`); tests/e2e/fixtures/upgrade-matrix.mjs
/// counts them here. One after which an older version would lose or spoil
/// something by opening the library says so in its SQL, with its own number:
/// `PRAGMA application_id = <n>;` (`newer`, "The mark"), and the copy from
/// before it stays (`keep_before_upgrade`).
pub(crate) const MIGRATIONS: &[&str] = &[
    SCHEMA,
    MIGRATE_V2,
    MIGRATE_V3,
    MIGRATE_V4,
    MIGRATE_V5,
    MIGRATE_V6,
    MIGRATE_V7,
    MIGRATE_V8,
    MIGRATE_V9,
    MIGRATE_V10,
    MIGRATE_V11,
    MIGRATE_V12,
    MIGRATE_V13,
    MIGRATE_V14,
    MIGRATE_V15,
    MIGRATE_V16,
    MIGRATE_V17,
    MIGRATE_V18,
    MIGRATE_V19,
    MIGRATE_V20,
    MIGRATE_V21,
    MIGRATE_V22,
    MIGRATE_V23,
    MIGRATE_V24,
    MIGRATE_V25,
    MIGRATE_V26,
    MIGRATE_V27,
    MIGRATE_V28,
    MIGRATE_V29,
    MIGRATE_V30,
    MIGRATE_V31,
    MIGRATE_V32,
    MIGRATE_V33,
    MIGRATE_V34,
    MIGRATE_V35,
    MIGRATE_V36,
    MIGRATE_V37,
    MIGRATE_V38,
    MIGRATE_BUILT_PATHS,
    MIGRATE_V40,
    MIGRATE_V41,
    MIGRATE_V42,
    MIGRATE_V43,
    MIGRATE_V44,
    MIGRATE_V45,
    MIGRATE_V46,
    MIGRATE_V47,
    MIGRATE_V48,
    MIGRATE_V49,
    MIGRATE_V50,
    MIGRATE_V51,
    MIGRATE_V52,
    MIGRATE_FOLDERS,
    MIGRATE_V54,
    MIGRATE_V55,
];

/// How many copies of the library from before upgrades are kept, besides
/// those that stay (`copy_named`).
const KEPT_COPIES: usize = 2;

/// How long a copy from before an upgrade is kept: time to find an upgrade
/// gone wrong, but not for good, as a copy keeps what's been deleted since
/// (the privacy page says so). Not one that stays (`copy_named`).
const COPIES_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// The copy of the library from before an upgrade that a file named `name`
/// is, if it is one: its format, and whether it's kept till its user deletes
/// it.
///
/// - `library-v<format>.sqlite` goes in time (`keep_before_upgrade`,
///   `tidy_copies`).
/// - `library-kept-v<format>.sqlite` stays: it was made before the library
///   was marked (`newer`, "The mark"), so it's the only way back to the
///   versions before. Those before 0.7.4 look at no mark: opened on that
///   library they'd delete the way back as an old copy, if they knew its name.
pub(crate) fn copy_named(name: &str) -> Option<(i32, bool)> {
    let name = name.strip_prefix("library-")?.strip_suffix(".sqlite")?;
    let (format, kept) = name.strip_prefix("kept-").map_or((name, false), |format| (format, true));
    Some((format.strip_prefix('v')?.parse().ok()?, kept))
}

/// Whether `name` is a copy of the library from before an upgrade, of either
/// kind.
pub(crate) fn is_copy(name: &str) -> bool {
    copy_named(name).is_some()
}

/// Whether `name` is one that goes in time.
fn is_passing_copy(name: &str) -> bool {
    copy_named(name).is_some_and(|(_, kept)| !kept)
}

/// Takes away a link where SQLite keeps a file of its own beside the
/// database at `path`: Windows' would write through it, and elsewhere the
/// database wouldn't open. SQLite makes none itself.
fn clear_links_beside(path: &Path) -> std::io::Result<()> {
    ["-wal", "-shm", "-journal"].iter().try_for_each(|suffix| {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        crate::fresh::clear_link(Path::new(&file))
    })
}

/// Copies the library at `path` (format `version`, open on `conn`) to
/// `library-v<version>.sqlite` beside it before it's upgraded, whole and as
/// it stands (VACUUM INTO), and removes all but the newest copies. One that
/// can't be made whole leaves nothing: on a full disk, the part of it there
/// was room for would keep it full.
/// To `library-kept-v<version>.sqlite` if the upgrade marks it: that one
/// stays (`copy_named`).
fn keep_before_upgrade(conn: &Connection, path: &Path, version: i32) -> Result<()> {
    let Some(dir) = path.parent().filter(|_| path.is_file()) else { return Ok(()) };
    let marks = MIGRATIONS.iter().skip(version as usize).any(|sql| sql.contains("application_id"));
    let copy = dir.join(format!("library-{}v{version}.sqlite", if marks { "kept-" } else { "" }));
    let _ = std::fs::remove_file(&copy);
    clear_links_beside(&copy)?;
    // The path's bytes, which may not be UTF-8: a name made from a lossy copy
    // of it isn't the file's. VACUUM INTO takes nothing but text.
    let made = conn.execute("VACUUM INTO CAST(?1 AS TEXT)", [copy.as_os_str().as_encoded_bytes()]);
    if made.is_err() {
        let mut journal = copy.clone().into_os_string();
        journal.push("-journal");
        for part in [copy.as_path(), Path::new(&journal)] {
            let _ = std::fs::remove_file(part);
        }
    }
    made.with_context(|| format!("keep a copy of the library at {} before upgrading it", crate::tools::shown(&copy)))?;
    // The one just made kept, and the newest of the others, by when they were
    // made: a clock that was ahead then, or is behind now, dates them after it.
    let mut copies: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            is_passing_copy(&e.file_name().to_string_lossy()).then_some(())?;
            Some((e.metadata().ok()?.modified().ok()?, e.path()))
        })
        .collect();
    copies.sort_by_key(|(made, path)| (*path != copy, std::cmp::Reverse(*made)));
    for (_, old) in copies.into_iter().skip(KEPT_COPIES) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// Removes the copies from before upgrades (`keep_before_upgrade`) beside
/// the library at `path` that were made more than `max_age` ago.
fn tidy_copies(path: &Path, max_age: std::time::Duration) {
    let Some(entries) = path.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    for entry in entries.flatten() {
        let old =
            entry.metadata().and_then(|m| m.modified()).is_ok_and(|made| made.elapsed().is_ok_and(|age| age > max_age));
        if is_passing_copy(&entry.file_name().to_string_lossy()) && old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What kept a library from opening (`whats_wrong`), which says what can be
/// done about it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Wrong {
    /// Its file can't be read, as a damaged one can't: a new library can take
    /// its place (`set_aside`).
    Library,
    /// A folder of it is a link (`Paths::linked_folders`), so it isn't opened.
    Linked,
    /// The disk it's on is full.
    Full,
    /// Another program is using it.
    Busy,
    /// Something else, the library itself being well: it's on a drive that's
    /// away, say, this user may not read or write it, or a folder can't be had.
    Other,
}

/// What `e`, met opening the library `paths` lays out, says is wrong.
pub fn whats_wrong(e: &anyhow::Error, paths: &crate::Paths) -> Wrong {
    use rusqlite::ErrorCode::{
        CannotOpen, DatabaseBusy, DatabaseLocked, DiskFull, PermissionDenied, ReadOnly, SystemIoFailure,
    };
    if let Some(e) = e.chain().find_map(|c| c.downcast_ref()) {
        return if crate::is_full(e) { Wrong::Full } else { Wrong::Other };
    }
    match sqlite_code(e) {
        Some(DiskFull) => Wrong::Full,
        // All SQLite says of a file beside the library it had no room for.
        Some(SystemIoFailure | CannotOpen) if paths.no_room() => Wrong::Full,
        Some(DatabaseBusy | DatabaseLocked) => Wrong::Busy,
        // (A damaged one opens, and then can't be read.)
        Some(ReadOnly | PermissionDenied | CannotOpen) => Wrong::Other,
        _ => Wrong::Library,
    }
}

/// Whether `e` is that another connection, or another program, was writing to
/// the library all the while a write waited its turn.
pub fn is_busy(e: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
    matches!(sqlite_code(e), Some(DatabaseBusy | DatabaseLocked))
}

/// What SQLite said was wrong, if it's behind `e`.
fn sqlite_code(e: &anyhow::Error) -> Option<rusqlite::ErrorCode> {
    e.chain().find_map(|c| c.downcast_ref::<rusqlite::Error>()?.sqlite_error_code())
}

/// The copies of the library `paths` lays out that stay till they're deleted
/// (`copy_named`), for Settings to say what they take and to delete them:
/// nothing tells when the way back is no longer wanted.
///
/// Settings calls them the library from before 0.7.5. Once a later migration
/// marks the library too, the copy from before that one is among them, and
/// those words are to change with it.
pub fn kept_copies(paths: &crate::Paths) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(&paths.root).into_iter().flatten().flatten();
    let files = entries.filter(|e| e.file_type().is_ok_and(|t| t.is_file()));
    let kept = |name: &str| copy_named(name).is_some_and(|(_, kept)| kept);
    files.filter(|e| kept(&e.file_name().to_string_lossy())).map(|e| e.path()).collect()
}

/// Moves the library that `paths` lays out out of the way, so a new one is
/// made in its place: into a folder `library-broken-<date>` (`-2`… if
/// taken) beside it, in the same layout, never deleted, for recovering or
/// sending with a bug report. Its file goes, with its WAL and shared memory
/// files and its copies from before upgrades (`keep_before_upgrade`), and
/// so do its own folders and files (`Paths::library_files`): its videos,
/// clips and the rest, a newer version's too, as a new library's ids start
/// again at 1. Left in place, the next start's tidies would delete them as
/// no VOD's (and the copies as old), and its first VODs and clips would
/// write over them.
/// All or nothing: if one can't be moved, what was goes back, and the
/// error names a file another app has open (`in_use`), the one reason
/// Windows refuses, or, if something couldn't go back, what's left set
/// aside. Its file goes last, so killed partway, the next start finds the
/// library still, and it can be set aside again: with that gone first, a new
/// one was made among the old one's videos and clips. Returns the folder its
/// file went to.
pub fn set_aside(paths: &crate::Paths) -> Result<PathBuf> {
    set_aside_with(paths, &|from, to| std::fs::rename(from, to), &in_use)
}

/// `set_aside`, moving each file or folder with `rename` and asking
/// `in_use` which file another app has open when a move fails.
fn set_aside_with(
    paths: &crate::Paths,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
    in_use: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Result<PathBuf> {
    let name = broken_name("library", "", |name| {
        let aside = paths.aside(name);
        !aside.root.exists() && !aside.local.exists()
    })?;
    let aside = paths.aside(&name);
    // Built from the path as the system has it: a name made from a lossy
    // copy (`display`) of a path that isn't UTF-8 isn't the file's.
    let side = |db: &Path, suffix: &str| {
        let mut name = db.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let mut moves: Vec<_> = paths.library_files().into_iter().zip(aside.library_files()).collect();
    let copies = paths.db().parent().and_then(|dir| std::fs::read_dir(dir).ok());
    for entry in copies.into_iter().flatten().flatten() {
        if is_copy(&entry.file_name().to_string_lossy()) {
            moves.push((entry.path(), aside.db().with_file_name(entry.file_name())));
        }
    }
    moves.extend(["-wal", "-shm", ""].map(|suffix| (side(&paths.db(), suffix), side(&aside.db(), suffix))));
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    // The file another app has open, if that's what stopped a move.
    let mut open = None;
    let moving = (|| {
        std::fs::create_dir_all(&aside.root)?;
        std::fs::create_dir_all(&aside.local)?;
        for (from, to) in moves {
            // Not there, there's nothing to move; the library's file too, as
            // one with a linked folder isn't opened, which makes it.
            let gone = |e: std::io::Error| from != paths.db() || e.kind() == std::io::ErrorKind::NotFound;
            if std::fs::symlink_metadata(&from).is_err_and(gone) {
                continue;
            }
            if let Err(e) = rename(&from, &to) {
                open = in_use(&from);
                return Err(e)
                    .with_context(|| format!("move {} to {}", crate::tools::shown(&from), crate::tools::shown(&to)));
            }
            moved.push((from, to));
        }
        anyhow::Ok(())
    })();
    let Err(e) = moving else {
        paths.forget_homes();
        return Ok(aside.root);
    };
    let stuck: Vec<String> = moved
        .iter()
        .rev()
        .filter(|(from, to)| rename(to, from).is_err())
        .map(|(_, to)| crate::tools::shown(to))
        .collect();
    if stuck.is_empty() {
        let _ = std::fs::remove_dir(&aside.local);
        let _ = std::fs::remove_dir(&aside.root);
        return Err(match open {
            Some(open) => anyhow::anyhow!(
                "{} is open in another app. Close that app, then start a new library again.",
                crate::tools::shown(&open)
            ),
            None => e,
        });
    }
    // Part of the library is set aside: a new start would begin without
    // it, so it's named, to be moved back by hand first. The paths are
    // whole, as the split layout sets aside into two folders; the cause is
    // only what went wrong, as the in-use sentence's own advice (start
    // again) is the opposite of this one's.
    let cause = match open {
        Some(open) => format!("{} is open in another app", crate::tools::shown(&open)),
        None => format!("{e:#}"),
    };
    Err(anyhow::anyhow!(
        "The library is partly set aside: {} couldn't be moved back after this failed: {cause}. \
         Move them back where they were before trying again.",
        stuck.join(", ")
    ))
}

/// The first file at or under `path` that another app has open, on
/// Windows, where a folder holding one can't be moved: opened sharing
/// nothing, it's refused. Elsewhere an open file doesn't stop a move.
fn in_use(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let mut left = vec![path.to_path_buf()];
        while let Some(path) = left.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if meta.is_dir() {
                left.extend(std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
            } else if std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
            {
                return Some(path);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// The name a file or folder of `what` (library, settings, layers) unreadable
/// today is set aside under, the first that `free` says is free:
/// `<what>-broken-<date><ext>`, then `-2`, `-3`… before `ext`.
pub(crate) fn broken_name(what: &str, ext: &str, free: impl Fn(&str) -> bool) -> Result<String> {
    let date = date_of(now());
    (1..)
        .map(|n| if n == 1 { format!("{what}-broken-{date}{ext}") } else { format!("{what}-broken-{date}-{n}{ext}") })
        .find(|name| free(name))
        .context("no free name")
}

/// `secs` since 1970 as a UTC date, YYYY-MM-DD (Howard Hinnant's civil_from_days).
fn date_of(secs: i64) -> String {
    let z = secs.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `secs` since 1970 as an RFC 3339 time in UTC, to the nearest second
/// (`2026-10-14T18:00:05Z`).
pub fn utc_time(secs: f64) -> String {
    let secs = secs.round() as i64;
    let of_day = secs.rem_euclid(86400);
    format!("{}T{:02}:{:02}:{:02}Z", date_of(secs), of_day / 3600, of_day / 60 % 60, of_day % 60)
}

/// v48: 0.5.0 to 0.7.3 wrote a kept stretch's lines with their words run
/// together ("Youknowwhat"). A transcribed line is its words with a space
/// between (transcript.rs `Segmenter`), so one that is exactly its words run
/// together was written so, and is made what it was. A stretch any of which
/// was imported is left as it is, and so is a line that names its speaker,
/// as only an import's does: an import's text needn't be its words (another
/// language's spaces, a corrected line), and the VOD that had it is gone.
///
/// They also gave a stretch within a pause of a line the whole line, without
/// its words, as if it were said there. A transcribed line always has words,
/// and a pause in one is `MAX_GAP` at most, so under the same guards a line
/// without any, over all of so short a stretch and alone in it, is such a
/// line, and goes.
fn kept_lines(conn: &Connection) -> Result<()> {
    let transcribed = "platform = 'realized'
        AND NOT EXISTS (SELECT 1 FROM stretches s WHERE s.vod_id = vods.id AND s.model = ?1)";
    conn.execute(
        &format!(
            "DELETE FROM segments WHERE words = '[]' AND speaker IS NULL AND start = 0
               AND vod_id IN (SELECT id FROM vods WHERE {transcribed} AND duration <= ?2)
               AND end >= (SELECT duration FROM vods WHERE id = segments.vod_id) - 1e-6
               AND NOT EXISTS (SELECT 1 FROM segments o WHERE o.vod_id = segments.vod_id AND o.id <> segments.id)"
        ),
        params![crate::model::IMPORTED_MODEL, crate::transcript::MAX_GAP + 1e-6],
    )?;
    let mut joined: Vec<(i64, String, String)> = Vec::new();
    let mut stmt = conn.prepare(&format!(
        "SELECT id, text, words FROM segments
         WHERE vod_id IN (SELECT id FROM vods WHERE {transcribed}) AND speaker IS NULL"
    ))?;
    let mut rows = stmt.query([crate::model::IMPORTED_MODEL])?;
    while let Some(row) = rows.next()? {
        let (id, text, words): (i64, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let words: Vec<Word> = serde_json::from_str(&words).unwrap_or_default();
        let words: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        // A transcribed word has no space of its own (`tokens_to_words`).
        let bare = words.iter().all(|w| !w.is_empty() && !w.contains(char::is_whitespace));
        if words.len() > 1 && bare && words.concat() == text {
            joined.push((id, text, words.join(" ")));
        }
    }
    // The search index is told by hand: no trigger does as a line changes.
    let mut out = conn.prepare("INSERT INTO segments_fts (segments_fts, rowid, text) VALUES ('delete', ?1, ?2)")?;
    let mut update = conn.prepare("UPDATE segments SET text = ?2 WHERE id = ?1")?;
    let mut index = conn.prepare("INSERT INTO segments_fts (rowid, text) VALUES (?1, ?2)")?;
    for (id, was, text) in joined {
        out.execute(params![id, was])?;
        update.execute(params![id, text])?;
        index.execute(params![id, text])?;
    }
    Ok(())
}

/// v22: the struck stretches, kept as JSON pairs of seconds till then, as
/// pairs of flicks.
fn struck_to_flicks(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id, struck FROM items WHERE struck != '[]'")?;
    let rows: Vec<(i64, String)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    for (id, struck) in rows {
        let seconds: Vec<(f64, f64)> = serde_json::from_str(&struck).unwrap_or_default();
        let flicks: Vec<(i64, i64)> =
            seconds.iter().map(|&(a, b)| (Flicks::from_seconds(a).0, Flicks::from_seconds(b).0)).collect();
        conn.execute("UPDATE items SET struck = ?2 WHERE id = ?1", params![id, serde_json::to_string(&flicks)?])?;
    }
    Ok(())
}

/// v46 (`MIGRATE_V46`): each stretch struck out of a piece taken out, as
/// Delete takes a stretch out (`edits::cutting_out`, `Db::remove_edit_stretch`):
/// the piece split at its ends, what's between gone, each part a piece of its
/// own in the piece's place (its group, its order), with its title and where
/// it came from. The parts are what the piece played, slivers left out, so it
/// plays as it did; a piece that played nothing goes, and a group it leaves
/// empty with it. A chapter 0.7.3 showed where its piece played again after
/// its struck moment moves there (`struck_chapters`), so it shows where it
/// did. A clip of a clip bar that would be left with no piece (struck all the
/// way through) is left whole instead, its struck stretches emptied: it stays
/// on its bar and plays its stretch again (decided for 0.7.4). No revision
/// moves: what's made of a clip is still of what it plays (`Db::made_of`),
/// and a clip bar's clip left one piece (`made_straight`) is recorded as made so.
fn struck_to_splits(conn: &Connection) -> Result<()> {
    let mut stmt =
        conn.prepare("SELECT DISTINCT clip_id FROM items WHERE kind = 'piece' AND struck != '[]' ORDER BY clip_id")?;
    let clips: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for &clip in &clips {
        let pieces = struck_pieces(conn, clip)?;
        let on_bar: bool =
            conn.query_row("SELECT bar_of IS NOT NULL FROM clips WHERE id = ?1", [clip], |r| r.get(0))?;
        if on_bar && pieces.iter().all(|p| p.parts.is_empty()) {
            conn.execute("UPDATE items SET struck = '[]' WHERE clip_id = ?1", [clip])?;
            continue;
        }
        struck_chapters(conn, clip, &pieces)?;
        for piece in pieces.iter().filter(|p| p.struck) {
            split_struck(conn, clip, piece)?;
        }
        // Groups left empty, from the innermost out.
        while conn.execute(
            "DELETE FROM items WHERE clip_id = ?1 AND kind = 'group'
             AND NOT EXISTS (SELECT 1 FROM items i WHERE i.parent = items.id)",
            [clip],
        )? > 0
        {}
        made_straight(conn, clip)?;
    }
    Ok(())
}

/// A piece of a clip as v46 meets it: its row's stretch (flicks, `end` None
/// to its VOD's end), its stretch in seconds (`to` its VOD's end, however
/// long that turns out to be), and what it played (`parts`).
struct StruckPiece {
    id: i64,
    parent: Option<i64>,
    vod_id: i64,
    start: i64,
    end: Option<i64>,
    from: f64,
    to: f64,
    struck: bool,
    parts: Vec<(f64, f64)>,
}

/// Clip `clip`'s pieces in its order (each group's where the group is, as
/// `Db::item_rows` walks them), as v46 meets them.
fn struck_pieces(conn: &Connection, clip: i64) -> Result<Vec<StruckPiece>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.parent, i.vod_id, i.start, i.end, i.struck, v.duration
         FROM items i LEFT JOIN vods v ON v.id = i.vod_id WHERE i.clip_id = ?1 ORDER BY i.position, i.id",
    )?;
    type Item = (i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>, String, Option<f64>);
    let items: Vec<Item> = stmt
        .query_map([clip], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
        .collect::<rusqlite::Result<_>>()?;
    fn walk(items: &[Item], parent: Option<i64>, out: &mut Vec<StruckPiece>) {
        for (id, within, vod_id, start, end, struck, duration) in items.iter().filter(|i| i.1 == parent) {
            let Some(vod_id) = vod_id else {
                walk(items, Some(*id), out);
                continue;
            };
            let start = start.unwrap_or(0);
            let stretches: Vec<(f64, f64)> = serde_json::from_str::<Vec<(i64, i64)>>(struck)
                .unwrap_or_default()
                .into_iter()
                .map(|(a, b)| (Flicks(a).seconds(), Flicks(b).seconds()))
                .collect();
            let from = Flicks(start).seconds();
            let to = end.map(|e| Flicks(e).seconds()).or(*duration).unwrap_or(f64::INFINITY);
            out.push(StruckPiece {
                id: *id,
                parent: *within,
                vod_id: *vod_id,
                start,
                end: *end,
                from,
                to,
                struck: struck != "[]",
                parts: played_less(from, to, &stretches),
            });
        }
    }
    let mut out = Vec::new();
    walk(&items, None, &mut out);
    Ok(out)
}

/// v46: clip `clip`'s chapters as 0.7.3 placed them in its `pieces`
/// (`edits::place_marks` then, each in the first piece of its VOD that
/// plays its moment, or plays again after it within the piece). One placed
/// where a piece played again after a struck stretch moves to where that
/// part now starts, so it shows there still, and the chapters of a file
/// made of the clip are as they were. A highlight stays on its moment,
/// hidden as 0.7.3 hid it; a chapter struck to its piece's very end, with
/// no part after it there, stays too, and is placed by today's rule.
fn struck_chapters(conn: &Connection, clip: i64, pieces: &[StruckPiece]) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id, vod_id, at FROM marks WHERE clip_id = ?1 AND kind = 'chapter'")?;
    let chapters: Vec<(i64, i64, i64)> =
        stmt.query_map([clip], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    for (id, vod_id, at) in chapters {
        let moment = Flicks(at).seconds();
        let placed = pieces.iter().filter(|p| p.vod_id == vod_id).find_map(|p| {
            p.parts.iter().find_map(|&(a, b)| {
                if moment >= a && moment < b {
                    Some(None)
                } else if moment < a && moment >= p.from {
                    Some(Some(a))
                } else {
                    None
                }
            })
        });
        if let Some(Some(a)) = placed {
            conn.execute("UPDATE marks SET at = ?2 WHERE id = ?1", params![id, Flicks::from_seconds(a).0])?;
        }
    }
    Ok(())
}

/// v46: struck piece `piece` of clip `clip` split into its parts (none: it goes).
fn split_struck(conn: &Connection, clip: i64, piece: &StruckPiece) -> Result<()> {
    let id = piece.id;
    conn.execute("UPDATE items SET struck = '[]' WHERE id = ?1", [id])?;
    let Some((first, rest)) = piece.parts.split_first() else {
        conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
        return Ok(());
    };
    // A part's ends as the record keeps them: the piece's own where they're
    // its, so one to its VOD's end still is.
    let at = |t: f64| if t == piece.from { piece.start } else { Flicks::from_seconds(t).0 };
    let until = |t: f64| if t == piece.to { piece.end } else { Some(Flicks::from_seconds(t).0) };
    conn.execute("UPDATE items SET start = ?2, end = ?3 WHERE id = ?1", params![id, at(first.0), until(first.1)])?;
    let mut made = Vec::with_capacity(rest.len());
    for &(a, b) in rest {
        conn.execute(
            "INSERT INTO items (clip_id, parent, position, kind, vod_id, start, end, title, origin, fps_num, fps_den)
             SELECT clip_id, parent, position, kind, vod_id, ?2, ?3, title, origin, fps_num, fps_den
             FROM items WHERE id = ?1",
            params![id, at(a), until(b)],
        )?;
        made.push(conn.last_insert_rowid());
    }
    if made.is_empty() {
        return Ok(());
    }
    // The parts right after the piece, among what's beside it.
    let mut stmt = conn.prepare("SELECT id FROM items WHERE clip_id = ?1 AND parent IS ?2 ORDER BY position, id")?;
    let mut order: Vec<i64> =
        stmt.query_map(params![clip, piece.parent], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    order.retain(|i| !made.contains(i));
    let after = order.iter().position(|&i| i == id).map_or(order.len(), |i| i + 1);
    order.splice(after..after, made);
    for (position, item) in order.iter().enumerate() {
        conn.execute("UPDATE items SET position = ?2 WHERE id = ?1", params![item, position as i64])?;
    }
    Ok(())
}

/// What 0.7.3 played of `start`..`end` less the `struck` stretches (any
/// order, overlapping or not), slivers left out: v46's parts.
fn played_less(start: f64, end: f64, struck: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut cuts: Vec<(f64, f64)> = struck.iter().copied().filter(|(a, b)| b > a).collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut at = start;
    for (a, b) in cuts {
        if a > at {
            out.push((at, a.min(end)));
        }
        at = at.max(b);
        if at >= end {
            break;
        }
    }
    if at < end {
        out.push((at, end));
    }
    out.retain(|(a, b)| b - a >= crate::edits::SLIVER);
    out
}

/// v46: clip `clip`, if it's a clip bar's left one piece, not in a group, is
/// cut straight from its VOD from now on (`edits::cut_whole`), and what its
/// file is made of counts only what plays (`Db::made_of`). Its file, made as
/// an edit is, was of `(title, plays, chapters)`: if that title and what
/// plays are still the clip's, the file is of what it plays now, and is
/// recorded so rather than made again.
fn made_straight(conn: &Connection, clip: i64) -> Result<()> {
    // What its file was made of, its title, and its piece: VOD, start, end, the VOD's length.
    type Row = (Option<String>, String, i64, i64, Option<i64>, Option<f64>);
    let row: Option<Row> = conn
        .query_row(
            "SELECT r.made_of, c.title, i.vod_id, i.start, i.end, v.duration
             FROM clips c JOIN renders r ON r.clip_id = c.id JOIN items i ON i.clip_id = c.id
             LEFT JOIN vods v ON v.id = i.vod_id
             WHERE c.id = ?1 AND c.bar_of IS NOT NULL AND i.kind = 'piece' AND i.parent IS NULL
               AND (SELECT count(*) FROM items WHERE clip_id = c.id) = 1",
            [clip],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?;
    let Some((Some(made_of), title, vod, start, end, duration)) = row else { return Ok(()) };
    type MadeOf = (String, Vec<(i64, i64, i64)>, serde_json::Value);
    let Ok((made_title, plays, _chapters)) = serde_json::from_str::<MadeOf>(&made_of) else { return Ok(()) };
    let us = |t: f64| (t * 1e6).round() as i64;
    let end = end.map(|e| Flicks(e).seconds()).or(duration).unwrap_or(0.0);
    let now = crate::edits::spans(Flicks(start).seconds(), end).into_iter().map(|(a, b)| (vod, us(a), us(b)));
    if made_title == title && plays == now.collect::<Vec<_>>() {
        let straight = serde_json::to_string(&("", plays, ()))?;
        conn.execute("UPDATE renders SET made_of = ?2 WHERE clip_id = ?1", params![clip, straight])?;
    }
    Ok(())
}

/// Between the parts of a long job on the library (a removed VOD's chat
/// erased a thousand messages at a time), lets a thread waiting for the
/// library's lock take it. A yield doesn't: the lock isn't fair, and the
/// job takes it back before the waiting thread has woken, so a quit or a
/// command could wait out the whole job (an erasure held the quit for over
/// three seconds, 2026-11-05). A millisecond is that thread's time to wake.
pub fn give_way() {
    std::thread::sleep(std::time::Duration::from_millis(1));
}

/// About how many pages of a search index are rewritten at a time
/// (`Db::tidy_part`): some tens of milliseconds, more where a word is in a
/// good part of the messages, which goes in one.
const TIDY_PART: i64 = 100;

/// Runs `part`, which does some of a long job and says whether there's more
/// (it's told if it has begun), till there's none, giving way between.
fn in_parts(mut part: impl FnMut(bool) -> Result<bool>) -> Result<()> {
    let mut begun = false;
    while part(begun)? {
        begun = true;
        give_way();
    }
    Ok(())
}

/// Rewrites both search indexes without the entries of rows deleted since
/// (`Db::tidy_index`), letting go of the library between the parts: an index
/// is every VOD's, seconds to rewrite where there's much chat. Once `stopped`
/// says so, it's left as it is, for the next one to do from the start.
pub fn tidy(db: &std::sync::Mutex<Db>, stopped: impl Fn() -> bool) -> Result<()> {
    for index in ["chat_fts", "segments_fts"] {
        in_parts(|begun| Ok(!stopped() && db.lock().unwrap().tidy_part(index, begun)?))?;
    }
    Ok(())
}

/// An extension column (`video_ext`, `file_ext`…) as the library reads it:
/// only one the app could have written, 1 to 10 ASCII letters and digits,
/// in lower case. Anything else (a separator, a `..`, from a library someone
/// else made) is read as none, the file unknown, so no path it builds can
/// leave the library's folders, and nothing is deleted for it.
pub(crate) fn ext_of(ext: Option<String>) -> Option<String> {
    ext.filter(|e| (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(|e| e.to_ascii_lowercase())
}

/// The name of a VOD's picture (`thumb`) as the library reads it: only one
/// the app could have written (`thumbs::mime`), or "" (it has none). Anything
/// else, a path to another file of the computer's from a library someone else
/// made, is read as none, so nothing opens it and a picture is fetched.
fn thumb_of(name: Option<String>) -> Option<String> {
    name.filter(|name| name.is_empty() || crate::thumbs::mime(name).is_some())
}

/// A VOD removed from the library, by whatever version, that had a folder of
/// its own (`MIGRATE_FOLDERS`): what tells which files there were its.
pub(crate) struct RemovedVod {
    pub id: i64,
    pub folder: String,
    /// The extensions of its kept video and of its received file (`ext_of`).
    pub video_ext: Option<String>,
    pub received_ext: Option<String>,
}

/// The whole video among the kept ones that's a VOD's though its row
/// doesn't say it has it (`MIGRATE_V49`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoLeft {
    /// The one it had, with this extension, not known to be deleted yet.
    Deleting(String),
    /// The same, by its name in the shared folder (`/` and the name, on its
    /// row), where a version from before 0.7.5 left it and it couldn't be
    /// moved to its place (`library`).
    Moved(String),
    /// The one its download makes, whatever its extension, on its way
    /// (`pipeline::on_its_way`); and with an extension, the one in its place
    /// too, about to be put there or just put there.
    Downloading(Option<String>),
}

/// Clip `id`'s file as its render row has it: built from its extension
/// (`file_ext`) and which make it is (`make`, `Paths::clip_make`), or where a
/// version from before 0.7.5 moved it (`moved_or_built`). A row
/// `library::settle` left as 0.7.1 wrote it, with only the full path
/// (`file_path`): the file in 0.7.1's clip folder (`Paths::old_clips`) where
/// it couldn't be linked in, else where its extension would build it, so a
/// file gone reads as gone (and the clip comes off its bar,
/// `forget_gone_clips`) rather than as none at all.
pub(crate) fn clip_file_of(
    files: &crate::Paths,
    id: i64,
    ext: Option<String>,
    make: Option<i64>,
    old: Option<String>,
) -> Option<String> {
    if let Some(ext) = ext_of(ext) {
        let built = files.clip_make(id, make.unwrap_or(0), &ext);
        return Some(moved_or_built(files, built, old, Home::clips));
    }
    let old = old?;
    if files.old_clips.as_deref().is_some_and(|dir| crate::library::named_inside(Path::new(&old), dir)) {
        return Some(old);
    }
    let ext = ext_of(Path::new(&old).extension().and_then(|e| e.to_str()).map(str::to_owned))?;
    Some(shown(&files.clip_file(id, &ext)))
}

/// Where a file its row has at `built` is: there, or in the shared folder of
/// its `kind` where a version from before 0.7.5 moved it, as its row's old
/// column, `old`, says: `library::settle` moves it back, but at a later start
/// if another program had it open at this one.
fn moved_or_built(files: &crate::Paths, built: PathBuf, old: Option<String>, kind: fn(&Home) -> PathBuf) -> String {
    let built = shown(&built);
    old.filter(|old| *old != built && in_shared(files, old, kind)).unwrap_or(built)
}

/// Whether `old`, a path a row's old column says, is a file in the shared
/// folder of its `kind`.
fn in_shared(files: &crate::Paths, old: &str, kind: fn(&Home) -> PathBuf) -> bool {
    let old = Path::new(old);
    old.parent().is_some_and(|dir| dir == kind(&files.shared()))
        && std::fs::symlink_metadata(old).is_ok_and(|m| m.is_file())
}

/// Who may have a clip's (or edit's) file but the app, in
/// `renders.handed_out`: what a delete or a new make leaves (`clip_handed_out`,
/// `clip_file_handed_out`). The one place that says what its values mean.
///
/// Versions before kept 0, 1 and 2 of these for the whole clip, and read any
/// but 0 as handed out: a value new here must be one they keep more by, not
/// less. 0.7.3 and 0.7.4 leave `TAKEN` as it is over their own makes, make it `SHOWN` if
/// they note the clip themselves, and clear any only as a make replaces an own
/// file that went.
pub(crate) mod handed_out {
    /// No other app has it.
    pub(crate) const NOBODY: i64 = 0;
    /// Its names' folder was shown in the file manager. The user can take any
    /// from there and the app never hears of it, those a later make gets in
    /// that folder too: so it's of every make from then, and is never cleared.
    /// Versions before wrote it for a drag as well: which it was isn't known,
    /// so theirs stays too.
    pub(crate) const SHOWN: i64 = 1;
    /// Its own file itself went, not a name of it. The next make's is the
    /// app's own, but its names stay (`SHOWN`): whether their folder was
    /// shown before isn't kept beside this.
    pub(crate) const OWN_FILE: i64 = 2;
    /// An app took a name of the make it has, in a drag: cleared as the next
    /// is recorded.
    pub(crate) const TAKEN: i64 = -1;

    /// The mark once a file is recorded, in SQL, with the file's extension and
    /// make as parameters `ext` and `make`: as it was if there's no new file
    /// (none given, or the one it has). In the write that records the file, so
    /// no crash leaves one with the other's mark.
    pub(crate) fn once_recorded(ext: &str, make: &str) -> String {
        format!(
            "CASE WHEN {ext} IS NULL OR (file_ext IS {ext} AND coalesce(make, 0) = {make}) THEN handed_out
                 WHEN handed_out IN ({SHOWN}, {OWN_FILE}) THEN {SHOWN} ELSE {NOBODY} END"
        )
    }
}

/// The extension of clip (or edit) `id`'s file `file`, and which make it is:
/// it must be where `Paths::clip_make` builds one, as `built_ext` asks.
pub(crate) fn built_make(files: &crate::Paths, id: i64, file: &str) -> Result<(String, i64)> {
    let stem = Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let make = match stem.strip_prefix(&format!("{id}-")) {
        Some(n) => n.parse().with_context(|| format!("{file} isn't a make of clip {id}"))?,
        None => 0,
    };
    Ok((built_ext(file, |ext| files.clip_make(id, make, ext))?, make))
}

/// The extension of `file`, which must be `built(ext)`: where the library
/// keeps a file of its kind (`Paths`). Writers give the path they wrote,
/// built there; any other is refused, so no row can mean a file elsewhere.
pub(crate) fn built_ext(file: &str, built: impl Fn(&str) -> PathBuf) -> Result<String> {
    let path = Path::new(file);
    let ext = path.extension().and_then(|e| e.to_str()).with_context(|| format!("{file} has no extension"))?;
    let at = built(ext);
    anyhow::ensure!(at == path, "{file} isn't where the library keeps it ({})", at.display());
    Ok(ext.to_owned())
}

/// `path` as the library gives paths: a string, as the page and the
/// players take them.
pub(crate) fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Why nothing can be saved for now (`unsaved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsaved {
    /// The disk is full.
    Full,
    /// It takes no writes: read-only, or failing them.
    ReadOnly,
}

/// Why nothing can be saved for now, if that's what `e` came of: what failed
/// with it can be done once the disk has room again, or takes writes again.
pub fn unsaved(e: &anyhow::Error) -> Option<Unsaved> {
    e.chain().find_map(unsaved_by)
}

/// `unsaved`, of one error alone.
fn unsaved_by(cause: &(dyn std::error::Error + 'static)) -> Option<Unsaved> {
    use rusqlite::ErrorCode;
    use std::io::ErrorKind;
    if let Some(e) = cause.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error()) {
        return match (e.code, e.extended_code) {
            (ErrorCode::DiskFull, _) => Some(Unsaved::Full),
            (ErrorCode::ReadOnly, _) | (_, ffi::SQLITE_IOERR_WRITE) => Some(Unsaved::ReadOnly),
            _ => None,
        };
    }
    match cause.downcast_ref::<std::io::Error>()?.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Some(Unsaved::Full),
        ErrorKind::ReadOnlyFilesystem => Some(Unsaved::ReadOnly),
        _ => None,
    }
}

/// Whether the disk refused the write that failed with `cause`: for a reason
/// `unsaved` names, or with any other I/O error of SQLite's (a flush that
/// fails, a drive gone), which say less of what can be done about it.
fn disk_refused(cause: &(dyn std::error::Error + 'static)) -> bool {
    let sqlite = cause.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error_code());
    unsaved_by(cause).is_some() || sqlite == Some(rusqlite::ErrorCode::SystemIoFailure)
}

/// How long a write waits for another connection's to be over before it
/// fails, "database is locked". A transaction takes a moment, but one whose
/// disk stops answering has the library till it does: half a minute has been
/// seen on a disk others kept busy. What a job had downloaded or made was lost
/// with a write that gave up sooner: its request failed, or stayed under way
/// with nothing working on it till the next start.
pub const TURN: Duration = Duration::from_secs(60);

/// How long one waits so that has someone waiting for it: as the app starts,
/// before there's a window to say anything in (`Db::open_at_start`), and as it
/// quits (`Db::stop_writes`). And all of a tidying that can be skipped, which
/// holds up the app's other writes (`Db::empty_log`).
const SHORT_TURN: Duration = Duration::from_secs(5);

/// How the writes of one connection wait for another's to be over: as with
/// SQLite's own timeout and at its pace, and it's known whether one gave up
/// (`Db::gave_up`).
struct Waits {
    /// The longest a write waits, in milliseconds.
    limit: AtomicU64,
    /// A write gave up, or its disk refused it, since this was last asked.
    gave_up: AtomicBool,
    /// What a test does to the library it's a connection to.
    #[cfg(any(test, feature = "testkit"))]
    library: &'static crate::testkit::library::Shared,
}

impl Waits {
    /// For a connection to the library at `path`, its writes waiting up to
    /// `limit`.
    fn new(path: &Path, limit: Duration) -> Box<Self> {
        #[cfg(not(any(test, feature = "testkit")))]
        let _ = path;
        Box::new(Self {
            limit: AtomicU64::new(limit.as_millis() as u64),
            gave_up: AtomicBool::new(false),
            #[cfg(any(test, feature = "testkit"))]
            library: crate::testkit::library::shared(path),
        })
    }

    /// Has `conn`'s writes wait so, for as long as it's open: `self` is to
    /// outlive it.
    fn set(&self, conn: &Connection) -> rusqlite::Result<()> {
        // SAFETY: the connection is open, and `self`, boxed, stays where it is
        // till the connection is closed (`Conn`, `Db::open_inner`).
        let set = unsafe {
            ffi::sqlite3_busy_handler(conn.handle(), Some(Self::wait), std::ptr::from_ref(self).cast_mut().cast())
        };
        if set == ffi::SQLITE_OK { Ok(()) } else { Err(rusqlite::Error::SqliteFailure(ffi::Error::new(set), None)) }
    }

    /// SQLite asks, of a write that has waited `times` times, whether it waits
    /// again (1, having waited) or gives up (0).
    unsafe extern "C" fn wait(waits: *mut c_void, times: c_int) -> c_int {
        // How long SQLite's own handler (`sqliteDefaultBusyCallback`) sleeps
        // each time, in milliseconds; then the last again, till the limit.
        const SLEEPS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];
        // SAFETY: what `set` gave, which outlives the connection.
        let waits = unsafe { &*waits.cast::<Self>() };
        let times = times as usize;
        let past = times.saturating_sub(SLEEPS.len()) as u64;
        let slept = SLEEPS.iter().take(times).sum::<u64>() + past * SLEEPS[SLEEPS.len() - 1];
        let left = waits.limit.load(Ordering::SeqCst).saturating_sub(slept);
        let sleep = Duration::from_millis(SLEEPS[times.min(SLEEPS.len() - 1)].min(left));
        #[cfg(any(test, feature = "testkit"))]
        let sleep = waits.library.waits(Duration::from_millis(slept), sleep);
        if sleep.is_zero() {
            waits.gave_up.store(true, Ordering::SeqCst);
            return 0;
        }
        std::thread::sleep(sleep);
        1
    }
}

/// A connection to the library. Each write made by itself (`execute`), and
/// each transaction (`Db::atomically`), that the disk refuses is noted for
/// `Db::gave_up`.
pub(crate) struct Conn {
    conn: Connection,
    /// What has its writes wait. After `conn`, which uses it till it's closed.
    waits: Box<Waits>,
}

impl Conn {
    pub(crate) fn execute(&self, sql: &str, params: impl rusqlite::Params) -> rusqlite::Result<usize> {
        self.conn.execute(sql, params).inspect_err(|e| self.failed(disk_refused(e)))
    }

    pub(crate) fn execute_batch(&self, sql: &str) -> rusqlite::Result<()> {
        self.conn.execute_batch(sql).inspect_err(|e| self.failed(disk_refused(e)))
    }

    /// A write failed, as the `disk` refused it or for another reason.
    fn failed(&self, disk: bool) {
        self.waits.gave_up.fetch_or(disk, Ordering::SeqCst);
    }
}

impl std::ops::Deref for Conn {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.conn
    }
}

impl std::ops::DerefMut for Conn {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

/// Has every commit made so far to the library `paths` lays out on the disk
/// itself, where a power cut or a crash of the system undoes none of them.
/// For what's about to delete or move a file because of a commit just made:
/// the library isn't flushed at each one (`Db::open_inner`), and with the
/// commit undone and the file gone, a clip or an edit has no file, or a file
/// no VOD. The app's own end, a crash or a kill, undoes no commit, so nothing
/// else needs this.
///
/// It waits for the disk, seconds if that's busy, so call it with the
/// library's lock let go of. It takes none of SQLite's either: what's written
/// meanwhile goes on.
pub fn flush(paths: &crate::Paths) -> Result<()> {
    // A test's library is never flushed; what would have been is kept for
    // its power cut.
    #[cfg(any(test, feature = "testkit"))]
    crate::testkit::library::flushed(paths)?;
    #[cfg(not(any(test, feature = "testkit")))]
    flush_log(&paths.db())?;
    Ok(())
}

/// Flushes the log of the library at `path`, as SQLite does after each commit
/// with `synchronous` at FULL. The commits no longer in the log are in the
/// library itself, which SQLite flushed as it moved them there: with no log
/// there's nothing to flush. SQLite's locks are on the library and its
/// `-shm`, never on the log, so closing this handle on it lets go of none.
#[cfg(any(test, not(feature = "testkit")))]
fn flush_log(path: &Path) -> Result<()> {
    // If `path` is a link to the library, SQLite has the log beside the library
    // itself, but on Windows beside the link.
    let library = if cfg!(unix) { std::fs::canonicalize(path).ok() } else { None };
    let mut log = library.unwrap_or_else(|| path.to_path_buf()).into_os_string();
    log.push("-wal");
    // Opened to write: Windows flushes no file opened only to be read.
    match std::fs::File::options().write(true).open(&log) {
        Ok(log) => sync(&log).context("flush the library to the disk"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("open the library's log to flush it"),
    }
}

/// Has the file at `path`, just made, on the disk itself, whole. For one that
/// is about to be the only copy left of what's in it: what's written is on the
/// disk only some time later, so a power cut just after the other was deleted
/// left this one empty or cut short. It waits for the disk as long as what's
/// left of the file takes to write, so call it with no lock held.
pub fn flush_file(path: &Path) -> Result<()> {
    // As with the library (`flush`), a test only keeps that it was.
    #[cfg(any(test, feature = "testkit"))]
    {
        crate::testkit::tools::held_at(crate::testkit::tools::At::FileFlush, path);
        crate::testkit::library::file_flushed(path);
    }
    #[cfg(not(any(test, feature = "testkit")))]
    sync_file(path)?;
    Ok(())
}

#[cfg(any(test, not(feature = "testkit")))]
fn sync_file(path: &Path) -> Result<()> {
    // Opened to write, as Windows needs (`flush_log`).
    let file = std::fs::File::options().write(true).open(path);
    file.and_then(|file| sync(&file)).with_context(|| format!("flush {} to the disk", crate::tools::shown(path)))?;
    // Its name too, which its folder has. Not every disk can: the file is
    // there all the same.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let _ = std::fs::File::open(dir).and_then(|dir| sync(&dir));
    }
    Ok(())
}

/// Has `file` (or a folder's own entries) on the disk itself: `File::sync_all`,
/// and on macOS, where that asks the disk to empty its own cache, a plain
/// flush on a disk that can't (a network one), as SQLite does. Every flush of
/// the app's goes through here: `sync_all` alone fails on such a disk.
pub fn sync(file: &std::fs::File) -> std::io::Result<()> {
    let synced = file.sync_all();
    #[cfg(target_os = "macos")]
    if synced.is_err() {
        use std::os::fd::AsRawFd;
        // SAFETY: the file is open for as long as it's borrowed.
        return match unsafe { libc::fsync(file.as_raw_fd()) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        };
    }
    synced
}

impl Db {
    /// Opens (making or upgrading it) the library at `path`, its files in
    /// the folder it's in.
    pub fn open(path: &Path) -> Result<Self> {
        let files = crate::Paths::new(path.parent().unwrap_or(Path::new("")));
        Self::open_with(path, files)
    }

    /// Opens (making or upgrading it) the library `paths` lays out.
    pub fn open_in(paths: &crate::Paths) -> Result<Self> {
        Self::open_with(&paths.db(), paths.clone())
    }

    /// `open_in` for the app as it starts, before its window is there: what it
    /// writes, an upgrade too, waits only `SHORT_TURN` for another program's
    /// or connection's, so a library that's busy is soon said to be. From
    /// `started` on it waits as any does.
    pub fn open_at_start(paths: &crate::Paths) -> Result<Self> {
        Self::open_waiting(&paths.db(), paths.clone(), SHORT_TURN)
    }

    /// The app has started (`open_at_start`): from now this connection's
    /// writes wait their turn as long as any other's (`TURN`).
    pub fn started(&self) -> Result<()> {
        self.turn.set(TURN);
        self.waits(TURN)
    }

    /// Has this connection's writes wait up to `limit` for another's.
    fn waits(&self, limit: Duration) -> Result<()> {
        self.conn.waits.limit.store(limit.as_millis() as u64, Ordering::SeqCst);
        Ok(())
    }

    /// Whether a write of this connection gave up waiting (`TURN`), or its
    /// disk refused it, since this was last asked: what it was to save isn't
    /// saved. One refused for what it is doesn't count.
    pub fn gave_up(&self) -> bool {
        self.conn.waits.gave_up.swap(false, Ordering::SeqCst)
    }

    /// Does `work`, its writes waiting no longer than `limit` for another
    /// connection's; those after wait as long as before.
    pub fn within<T>(&self, limit: Duration, work: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.waits(limit)?;
        let done = work(self);
        self.waits(self.turn.get())?;
        done
    }

    fn open_with(path: &Path, files: crate::Paths) -> Result<Self> {
        Self::open_waiting(path, files, TURN)
    }

    fn open_waiting(path: &Path, files: crate::Paths, turn: Duration) -> Result<Self> {
        // Files recorded where they were before 0.7.2 are moved by the app
        // once, as it starts (`library::settle`), not at every open: a job's
        // own connection opened mid-session would move a file under another
        // job that has its path.
        Self::open_inner(path, files, turn)
            .and_then(|db| db.know_homes().map(|()| db))
            .with_context(|| format!("open the library at {}", crate::tools::shown(path)))
    }

    /// Tells the paths which folder each row's files are in (`homes`).
    fn know_homes(&self) -> Result<()> {
        let folders = |table: &str| -> Result<Vec<(i64, Option<String>)>> {
            let mut stmt = self.conn.prepare(&format!("SELECT id, folder FROM {table}"))?;
            Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
        };
        self.files.know_homes(folders("vods")?, folders("clips")?);
        Ok(())
    }

    /// A second connection to the library at `path`, for reading only, opened
    /// after `open` (which makes and upgrades it). The library is in WAL mode,
    /// so reads here never wait for writes on the other connection (chat being
    /// saved, a VOD being deleted), and the other way around.
    pub fn open_reader(paths: &crate::Paths) -> Result<Self> {
        let path = paths.db();
        let conn = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("open the library at {} for reading", crate::tools::shown(&path)))?;
        let waits = Waits::new(&path, SHORT_TURN);
        waits.set(&conn)?;
        conn.execute_batch(HELD_CLIPS)?;
        let conn = Conn { conn, waits };
        Ok(Self { conn, files: paths.clone(), revised: RefCell::default(), turn: Cell::new(SHORT_TURN) })
    }

    /// Takes the library's write lock and keeps it: nothing more is written,
    /// on this connection or another, till the process ends. For quitting,
    /// so jobs whose processes are stopped then don't record a failure.
    pub fn stop_writes(&self) -> Result<()> {
        // Someone waits for the app to end: not as long as a job's write waits.
        self.stop_writes_within(SHORT_TURN)
    }

    /// `stop_writes`, waiting no longer than `limit` for another connection's
    /// write; if that isn't over by then, writes go on.
    pub fn stop_writes_within(&self, limit: Duration) -> Result<()> {
        self.within(limit, |db| Ok(db.conn.execute_batch("BEGIN IMMEDIATE")?))?;
        #[cfg(any(test, feature = "testkit"))]
        crate::testkit::library::set_stopped(&self.files, true);
        Ok(())
    }

    /// Whether `stop_writes` has stopped the writes: the app is quitting.
    /// A job stopped then leaves what it has of its work for the next start
    /// to carry on from, as it does after a crash.
    pub fn writes_stopped(&self) -> bool {
        // Every other transaction ends before the library is let go of.
        !self.conn.is_autocommit()
    }

    fn open_inner(path: &Path, files: crate::Paths, turn: Duration) -> Result<Self> {
        // Through a link to nothing SQLite may make a new library, where the
        // drive that's away would be.
        if let Some(said) = crate::leads_nowhere(path) {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, said).into());
        }
        clear_links_beside(path)?;
        // (Before the connection, to outlive it if this fails.)
        let waits = Waits::new(path, turn);
        let mut conn = Connection::open(path)?;
        waits.set(&conn)?;
        #[cfg(any(test, feature = "testkit"))]
        crate::testkit::library::has_room(&conn, path)?;
        // Transactions take the write lock when they begin, waiting (as above)
        // for another connection's to end. Begun deferred, one that reads and
        // then writes fails "database is locked" at once if another connection
        // (the worker's) has written since its read.
        conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        // A test's library is never flushed to the disk: a flush is what
        // survives a power cut, which no test has, and with one at each
        // commit every test waited on the disk, so a disk that stalled for
        // seconds (CI's Windows runners) failed what was waiting then.
        #[cfg(any(test, feature = "testkit"))]
        conn.execute_batch("PRAGMA synchronous = OFF;")?;
        // The app's library isn't flushed at each commit either, only when its
        // log is moved into it (a checkpoint): with WAL that keeps it whole
        // through a power cut or a crash of the system, which may undo the
        // last commits before it but never loses the library. Where a file
        // deleted or moved because of a commit would then be lost for good,
        // the commit is flushed first (`flush`). A flush at each commit waited
        // on the disk with the library's lock held: on a busy disk every
        // command and the page's news waited behind it for seconds, and the
        // process, waiting in the kernel, couldn't be ended.
        // The commit that moves the log, about one in each 4 MB written,
        // still waits so.
        #[cfg(not(any(test, feature = "testkit")))]
        conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
        // secure_delete zeroes freed pages, so a removed transcript doesn't linger in the file.
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")?;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if (version as usize) < MIGRATIONS.len() {
            // A copy as it was first, so an upgrade that turns out wrong can be
            // undone; no copy, no upgrade.
            if version > 0 {
                keep_before_upgrade(&conn, path, version)?;
            }
            let latest = MIGRATIONS.len();
            conn.execute_batch("BEGIN")?;
            for (done, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
                conn.execute_batch(&migration.replace("FLICKS", FLICKS))?;
                // What SQL alone can't do, after the migration it belongs to.
                match done + 1 {
                    22 => struck_to_flicks(&conn)?,
                    46 => struck_to_splits(&conn)?,
                    48 => kept_lines(&conn)?,
                    _ => {}
                }
            }
            conn.execute_batch(&format!("PRAGMA user_version = {latest}; COMMIT;"))?;
        } else if version as usize > MIGRATIONS.len() {
            // A newer VODscribe made this library (the user went back a version).
            // The migrations after 0.5.0's only add, or drop what no version reads (V44, the
            // stretches' `note`), so carry on rather than refuse to start. Going back to a version
            // before 0.5.0 isn't supported: V20, V22 and V23 drop tables and columns it reads.
            // The app doesn't get here with a library marked for a newer version (`newer`).
            eprintln!("{}: library format {version} is newer than this version knows", path.display());
        }
        tidy_copies(path, COPIES_KEPT_FOR);
        conn.execute_batch(GONE_MAKES)?;
        conn.execute_batch(HELD_CLIPS)?;
        Ok(Self { conn: Conn { conn, waits }, files, revised: RefCell::default(), turn: Cell::new(turn) })
    }

    /// Inserts a VOD, or returns the existing row if it was already added;
    /// with whether it's new to the library: inserted, or one removed with
    /// its video added back with nothing of what it had (`clear_gone`). One
    /// with an empty `thumbnail` is known to have none (`Vod::thumb`).
    pub fn add_vod(&self, info: &VodInfo) -> Result<(Vod, bool)> {
        if let Some(existing) = self.find_vod(&info.platform, &info.platform_id)? {
            if existing.listed {
                return Ok((existing, false));
            }
            // Removed and erased, its row kept for the session as a gone
            // source nothing uses (an undo may yet): what's left goes, and
            // it's added anew rather than listed again empty. Set aside while
            // its video isn't known to be deleted, which its row says is its.
            if self.is_gone(existing.id)? && self.uses(existing.id)? <= 0 {
                match self.video_left(existing.id)? {
                    Some(_) => self.set_aside(existing.id)?,
                    None => self.delete_vod(existing.id)?,
                }
            } else {
                // Taken out of the list but kept for other clips: listed
                // again, anew if it was removed with its video (`clear_gone`).
                let anew = self.atomically(|db| {
                    let gone = db.is_gone(existing.id)?;
                    if gone {
                        db.clear_gone(existing.id)?;
                    }
                    db.add_vod_clip(existing.id, &existing.info.title)?;
                    // Its marks went with the clip it had, an import's among them:
                    // what's published for it is to bring in again, not what it has.
                    db.conn.execute("UPDATE vods SET annotations_imported = NULL WHERE id = ?1", [existing.id])?;
                    Ok(gone)
                })?;
                return Ok((self.vod(existing.id)?.expect("just found"), anew));
            }
        }
        // A length of 0 (as a site or ffmpeg may give one it doesn't know) isn't one.
        let duration = info.duration.filter(|d| *d > 0.0);
        // New VODs go to the top of the library: their own clip does (`add_vod_clip`).
        let id = self.atomically(|db| {
            let id = db.id_for_vod(&info.platform, &info.platform_id)?;
            db.conn.execute(
                "INSERT INTO vods (id, platform, platform_id, url, title, channel, channel_login, channel_url, duration, thumbnail, thumb, published, started_at, status, added_at)
                 VALUES (?13, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CASE ?9 WHEN '' THEN '' END, ?10, ?11, 'queued', ?12)",
                params![
                    info.platform, info.platform_id, info.url, info.title, info.channel, info.channel_login, info.channel_url,
                    duration, info.thumbnail, info.published, info.started_at, now(), id
                ],
            )?;
            db.give_home(id, &info.platform, &info.platform_id)?;
            db.add_vod_clip(id, &info.title)?;
            Ok(id)
        })?;
        Ok((self.vod(id)?.expect("just inserted"), true))
    }

    /// Gives VOD `id`, just inserted, `platform`'s `platform_id`, a folder of
    /// its own for its files (`homes`), before it has any.
    pub(crate) fn give_home(&self, id: i64, platform: &str, platform_id: &str) -> Result<()> {
        let folder = crate::homes::source_folder(id, platform, platform_id);
        self.conn.execute("UPDATE vods SET folder = ?2 WHERE id = ?1", params![id, folder])?;
        self.files.set_vod_home(id, Some(folder));
        Ok(())
    }

    /// The VOD of `platform`'s `platform_id` in the library, listed or not.
    pub fn find_vod(&self, platform: &str, platform_id: &str) -> Result<Option<Vod>> {
        let sql = format!("SELECT {VOD_COLUMNS} FROM vods WHERE platform = ?1 AND platform_id = ?2");
        Ok(self.conn.query_row(&sql, params![platform, platform_id], |r| vod_from_row(r, &self.files)).optional()?)
    }

    pub fn vod(&self, id: i64) -> Result<Option<Vod>> {
        let sql = format!("SELECT {VOD_COLUMNS} FROM vods WHERE id = ?1");
        Ok(self.conn.query_row(&sql, [id], |r| vod_from_row(r, &self.files)).optional()?)
    }

    /// Every VOD, as a source: those in the library's list, in its order,
    /// then those only other clips use.
    pub fn vods(&self) -> Result<Vec<Vod>> {
        let sql = format!(
            "SELECT {VOD_COLUMNS} FROM vods LEFT JOIN vod_order o ON o.vod_id = vods.id
             ORDER BY o.position IS NULL, o.position, id DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt.query_map([], |r| vod_from_row(r, &self.files))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The VODs in the library's list, in its order.
    pub fn listed_vods(&self) -> Result<Vec<Vod>> {
        let sql = format!(
            "SELECT {VOD_COLUMNS} FROM vods JOIN vod_order o ON o.vod_id = vods.id ORDER BY o.position, id DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt.query_map([], |r| vod_from_row(r, &self.files))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether the library's list can be read, which the app has nothing to
    /// show without: an error if its file is damaged there. Opening a library
    /// reads only its first pages, so one damaged past them opens. A list
    /// this version can't read with nothing damaged, as a newer version
    /// changed it, is no error here: the app starts all the same.
    pub fn check_list(&self) -> Result<()> {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase, SystemIoFailure};
        match self.listed_vods() {
            Err(e) if matches!(sqlite_code(&e), Some(DatabaseCorrupt | NotADatabase | SystemIoFailure)) => Err(e),
            _ => Ok(()),
        }
    }

    /// Adds a clip of VOD `vod_id` from `start` to `end` seconds, after its
    /// others on the clip bar (a span of the VOD, `vod_span`: its end cut at
    /// the VOD's); `shown` if it goes in the bar. A snippet: a clip of one
    /// piece, hanging off the VOD's own clip.
    pub fn add_clip(&self, vod_id: i64, start: f64, end: f64, title: &str, shown: bool) -> Result<Clip> {
        let bar = self.vod_clip(vod_id)?.context("That VOD is gone.")?;
        let (start, end) = self.vod_span(vod_id, start, end)?;
        let add = |db: &Db| {
            let id = db.new_clip(title, crate::edits::Place::Bar(bar))?;
            db.conn.execute("UPDATE clips SET shown = ?2 WHERE id = ?1", params![id, shown])?;
            let range = (Flicks::from_seconds(start), Flicks::from_seconds(end));
            db.insert_piece(id, vod_id, range, "")?;
            db.copy_vod_marks(id, vod_id, range.0, range.1)?;
            Ok(id)
        };
        // One only dragged out isn't in the bar: no change to the VOD's clip.
        let id = if shown { self.change(bar, None, add)? } else { self.atomically(add)? };
        Ok(self.clip(id)?.expect("just inserted"))
    }

    pub fn clip(&self, id: i64) -> Result<Option<Clip>> {
        let sql = format!("SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN} WHERE c.id = ?1");
        self.conn
            .query_row(&sql, [id], |r| clip_from_row(r, &self.files))
            .optional()?
            .map(|c| self.measured(c))
            .transpose()
    }

    /// The id of every clip there is: the clips on a clip bar, the edits and
    /// the VODs' own.
    pub fn clip_ids(&self) -> Result<HashSet<i64>> {
        let mut stmt = self.conn.prepare("SELECT id FROM clips")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// `clip` with its length: what all its pieces play. One as it came
    /// (`Clip::plain`) has just the piece it was read with, so its pieces
    /// aren't read again.
    fn measured(&self, mut clip: Clip) -> Result<Clip> {
        if !clip.plain {
            clip.length = self.edit_pieces(clip.id)?.iter().flat_map(|p| p.spans()).map(|(a, b)| b - a).sum();
        }
        Ok(clip)
    }

    /// VOD `vod_id`'s clips (the snippets on its clip bar), in their order.
    pub fn clips(&self, vod_id: i64) -> Result<Vec<Clip>> {
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN}
             WHERE c.bar_of = (SELECT id FROM clips WHERE whole_of = ?1) ORDER BY c.bar_position, c.id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let clips: Vec<Clip> =
            stmt.query_map([vod_id], |r| clip_from_row(r, &self.files))?.collect::<rusqlite::Result<_>>()?;
        clips.into_iter().map(|c| self.measured(c)).collect()
    }

    /// The clips on listed clip `id`'s clip bar (an edit's), in their order.
    pub fn bar_clips(&self, id: i64) -> Result<Vec<Clip>> {
        let sql =
            format!("SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN} WHERE c.bar_of = ?1 ORDER BY c.bar_position, c.id");
        let mut stmt = self.conn.prepare(&sql)?;
        let clips: Vec<Clip> =
            stmt.query_map([id], |r| clip_from_row(r, &self.files))?.collect::<rusqlite::Result<_>>()?;
        clips.into_iter().map(|c| self.measured(c)).collect()
    }

    /// The clips of clip bar `id` that a stretch asked for again may be given
    /// as: all (`bar_clips`) but those deleted and held for an undo
    /// (`hold_clip`).
    pub(crate) fn clips_to_give(&self, id: i64) -> Result<Vec<Clip>> {
        let held = self.held_clips()?;
        let mut clips = self.bar_clips(id)?;
        clips.retain(|c| !held.contains(&c.id));
        Ok(clips)
    }

    /// Clips whose file is still to be made (or was being made when the app stopped).
    pub fn unfinished_clips(&self) -> Result<Vec<Clip>> {
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN}
             WHERE c.bar_of IS NOT NULL AND r.status IN ('waiting', 'cutting') ORDER BY c.id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt.query_map([], |r| clip_from_row(r, &self.files))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Moves clip `id` to `start`..`end` seconds of its VOD (`vod_span`); its
    /// file is to be made again.
    pub fn set_clip_range(&self, id: i64, start: f64, end: f64) -> Result<()> {
        let clip = self.clip(id)?.context("That clip is gone.")?;
        let (start, end) = self.vod_span(clip.vod_id, start, end)?;
        self.change(id, None, |db| {
            db.conn.execute(
                "UPDATE items SET start = ?2, end = ?3 WHERE id = (SELECT id FROM items WHERE clip_id = ?1 AND parent IS NULL ORDER BY position, id LIMIT 1)",
                params![id, Flicks::from_seconds(start).0, Flicks::from_seconds(end).0],
            )?;
            db.conn.execute("UPDATE renders SET status = 'waiting', error = NULL WHERE clip_id = ?1", [id])?;
            Ok(())
        })
    }

    /// Puts clip `id` in the clip bar.
    pub fn show_clip(&self, id: i64) -> Result<()> {
        let bar: Option<i64> =
            self.conn.query_row("SELECT bar_of FROM clips WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        let Some(bar) = bar else { return Ok(()) };
        self.change(bar, None, |db| {
            db.conn.execute("UPDATE clips SET shown = 1 WHERE id = ?1", [id])?;
            db.conn.execute("DELETE FROM temp.held_clips WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// Takes clip `id` off the clip bar, kept with its file (held for a paste
    /// of a cut, or for an undo): like one only dragged out, it's forgotten at
    /// the next start (`forget_hidden_clips`) unless something puts it back
    /// first.
    pub fn hide_clip(&self, id: i64) -> Result<()> {
        let bar: Option<i64> =
            self.conn.query_row("SELECT bar_of FROM clips WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        let Some(bar) = bar else { return Ok(()) };
        self.change(bar, None, |db| {
            db.conn.execute("UPDATE clips SET shown = 0 WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// Holds clip `id` for an undo or a redo: deleted, to whoever uses the
    /// app, but still in the library, off its bar (`hide_clip`) with its file,
    /// till it's shown again (`show_clip`) or deleted. So it isn't given for
    /// its stretch (`vod_clip_of`, `edit_clip_of`, a paste's), its file isn't
    /// footage (`footage::find`), and nothing is kept for it of a VOD removed
    /// (`pieces_using`).
    pub fn hold_clip(&self, id: i64) -> Result<()> {
        self.atomically(|db| {
            if db.clip(id)?.is_some_and(|clip| clip.shown) {
                db.hide_clip(id)?;
            }
            db.conn.execute("INSERT OR IGNORE INTO temp.held_clips (id) VALUES (?1)", [id])?;
            Ok(())
        })
    }

    /// The clips held for an undo or a redo (`hold_clip`).
    pub fn held_clips(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare("SELECT id FROM temp.held_clips ORDER BY id")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes that clip (or edit) `id`'s file was dragged out of the app: it's
    /// someone else's now, so it stays when the clip goes. Of the make it has
    /// now alone (`handed_out::TAKEN`).
    pub fn hand_out_clip(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE renders SET handed_out = ?2 WHERE clip_id = ?1 AND handed_out = ?3",
            params![id, handed_out::TAKEN, handed_out::NOBODY],
        )?;
        Ok(())
    }

    /// Notes that clip (or edit) `id`'s names were shown in their folder in
    /// the file manager (`handed_out::SHOWN`). One whose own file itself went
    /// stays so till its next make, which counts as shown.
    pub fn hand_out_shown(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE renders SET handed_out = ?2 WHERE clip_id = ?1 AND handed_out != ?3",
            params![id, handed_out::SHOWN, handed_out::OWN_FILE],
        )?;
        Ok(())
    }

    /// Notes that clip `id`'s own file itself (or edit `id`'s video) went to
    /// another app, as none could be made under a second name (a disk that
    /// takes no hard links, such as exFAT): from now the app never deletes
    /// it (`handed_out::OWN_FILE`).
    pub fn hand_out_clip_file(&self, id: i64) -> Result<()> {
        self.conn
            .execute("UPDATE renders SET handed_out = ?2 WHERE clip_id = ?1", params![id, handed_out::OWN_FILE])?;
        Ok(())
    }

    /// Clip (or edit) `id`'s mark (`handed_out`).
    fn handed_out(&self, id: i64) -> Result<i64> {
        let mark =
            self.conn.query_row("SELECT handed_out FROM renders WHERE clip_id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(mark.unwrap_or(handed_out::NOBODY))
    }

    /// Whether clip (or edit) `id`'s own file itself went to another app
    /// (`hand_out_clip_file`).
    pub fn clip_file_handed_out(&self, id: i64) -> Result<bool> {
        Ok(self.handed_out(id)? == handed_out::OWN_FILE)
    }

    /// Whether another app may have clip (or edit) `id`'s file, the make it
    /// has now: by a name of it, or that file itself.
    pub fn clip_handed_out(&self, id: i64) -> Result<bool> {
        Ok(self.handed_out(id)? != handed_out::NOBODY)
    }

    /// Whether any clip isn't in the clip bar: what `forget_hidden_clips`
    /// would forget.
    pub fn has_hidden_clips(&self) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM clips WHERE bar_of IS NOT NULL AND shown = 0)";
        Ok(self.conn.query_row(sql, [], |r| r.get(0))?)
    }

    /// Forgets the clips not in the clip bar (made only to be dragged out, or
    /// taken off it and held, for a paste or an undo), but those a clip pasted
    /// from them still needs (`held_for_pastes`). First `let_go` is given
    /// each one's id, its file and whether that was handed out to another app,
    /// to delete what's the app's: no file for one whose own file itself went
    /// (`hand_out_clip_file`), as it stays. Killed in between, they're all
    /// still here for the next start, while a file whose clip is forgotten
    /// would stay for good.
    pub fn forget_hidden_clips(&self, let_go: impl Fn(i64, Option<&str>, bool)) -> Result<()> {
        let needed: Vec<i64> = self.held_for_pastes()?.into_iter().map(|(_, held)| held).collect();
        let mut stmt = self.conn.prepare("SELECT id FROM clips WHERE bar_of IS NOT NULL AND shown = 0")?;
        let ids: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let gone: Vec<i64> = ids.into_iter().filter(|id| !needed.contains(id)).collect();
        for &id in &gone {
            let given = self.clip_file_handed_out(id)?;
            let file = self.clip(id)?.and_then(|c| c.file_path).filter(|_| !given);
            let_go(id, file.as_deref(), self.clip_handed_out(id)?);
        }
        self.atomically(|db| {
            for id in &gone {
                db.conn.execute("DELETE FROM clips WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    /// The clips on a clip bar that have never had a file, but play just what
    /// one on none, whose file is there, does, each with that one (one made as
    /// it is now if there's any): pasted from it, cut or deleted since, when
    /// the app ended before the paste was given a copy of its file, or when it
    /// couldn't be. (One made of the same stretch some other way is among
    /// them: that file has its frames too.)
    pub fn held_for_pastes(&self) -> Result<Vec<(i64, i64)>> {
        let ids = |which: &str| -> Result<Vec<i64>> {
            let sql = format!(
                "SELECT c.id FROM clips c JOIN renders r ON r.clip_id = c.id
                 WHERE c.bar_of IS NOT NULL AND {which} ORDER BY r.status != 'ready', c.id"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        };
        let mut held = Vec::new();
        for id in ids("c.shown = 0")? {
            let file = self.clip(id)?.and_then(|c| c.file_path);
            if file.is_some_and(|f| Path::new(&f).is_file())
                && let Some(state) = self.edit_state(id)?
            {
                held.push((id, state.items));
            }
        }
        let mut pastes = Vec::new();
        if held.is_empty() {
            return Ok(pastes);
        }
        for id in ids("c.shown = 1 AND r.status != 'ready'")? {
            if self.clip(id)?.is_some_and(|c| c.file_path.is_none())
                && let Some(state) = self.edit_state(id)?
                && let Some((of, _)) = held.iter().find(|(_, items)| *items == state.items)
            {
                pastes.push((id, *of));
            }
        }
        Ok(pastes)
    }

    pub fn rename_clip(&self, id: i64, title: &str) -> Result<()> {
        self.change(id, None, |db| {
            db.conn.execute("UPDATE clips SET title = ?2 WHERE id = ?1", params![id, title])?;
            Ok(())
        })
    }

    /// Records where clip `id`'s file is, unless its range has moved since
    /// `start`..`end` seconds was cut (it's being made again). True if recorded.
    /// What's marked of the file before goes or stays with a new one
    /// (`handed_out::once_recorded`).
    pub fn set_clip_file(
        &self,
        id: i64,
        start: f64,
        end: f64,
        status: ClipStatus,
        file: Option<&str>,
        error: Option<&str>,
    ) -> Result<bool> {
        let (ext, make) = file.map(|f| built_make(&self.files, id, f)).transpose()?.unzip();
        let mark = handed_out::once_recorded("?5", "?8");
        let n = self.conn.execute(
            &format!(
                "UPDATE renders SET status = ?4, file_ext = coalesce(?5, file_ext), file_path = coalesce(?7, file_path), error = ?6,
                 make = CASE WHEN ?5 IS NULL THEN make ELSE ?8 END,
                 handed_out = {mark}
             WHERE clip_id = ?1 AND EXISTS (
                 SELECT 1 FROM items WHERE clip_id = ?1 AND parent IS NULL AND start = ?2 AND end = ?3
                 ORDER BY position, id LIMIT 1)"
            ),
            params![id, Flicks::from_seconds(start).0, Flicks::from_seconds(end).0, status.as_str(), ext, error, file, make],
        )?;
        Ok(n > 0)
    }

    /// Where clip (or edit) `id`'s next make goes, as `ext`: a file of its
    /// own, after the one it has (`Paths::clip_make`). Recorded once it's
    /// made (`set_clip_file`, `set_edit_render`); one not recorded (it failed,
    /// or its range moved) leaves the next make the same path.
    pub fn next_clip_file(&self, id: i64, ext: &str) -> Result<PathBuf> {
        let make: Option<i64> = self
            .conn
            .query_row("SELECT make FROM renders WHERE clip_id = ?1", [id], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(self.files.clip_make(id, make.unwrap_or(0) + 1, ext))
    }

    /// What clip `id`'s file (or edit `id`'s video) was made with, if that's
    /// recorded (`set_made_as`).
    pub fn made_as(&self, id: i64) -> Result<Option<ClipEncoding>> {
        let made: Option<Option<String>> =
            self.conn.query_row("SELECT encoding FROM renders WHERE clip_id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(made.flatten().and_then(|e| serde_json::from_str(&e).ok()))
    }

    /// Records that clip `id`'s file (or edit `id`'s video) was made with
    /// `encoding`: None for one copied from a file made before that was
    /// recorded.
    pub fn set_made_as(&self, id: i64, encoding: Option<ClipEncoding>) -> Result<()> {
        let encoding = encoding.map(|e| serde_json::to_string(&e)).transpose()?;
        self.conn.execute("UPDATE renders SET encoding = ?2 WHERE clip_id = ?1", params![id, encoding])?;
        Ok(())
    }

    /// Deletes snippet `id`: a change to the clip whose bar it's in, if it's
    /// shown there.
    pub fn delete_clip(&self, id: i64) -> Result<()> {
        let delete = |db: &Db| {
            db.conn.execute(
                "INSERT INTO temp.gone_makes (id, make) SELECT clip_id, make FROM renders
                 WHERE clip_id = ?1 AND make IS NOT NULL
                 ON CONFLICT (id) DO UPDATE SET make = max(make, excluded.make)",
                [id],
            )?;
            db.conn.execute("DELETE FROM clips WHERE id = ?1", [id])?;
            db.conn.execute("DELETE FROM temp.held_clips WHERE id = ?1", [id])?;
            Ok(())
        };
        let bar: Option<i64> = self
            .conn
            .query_row("SELECT CASE WHEN shown THEN bar_of END FROM clips WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .flatten();
        match bar {
            Some(bar) => self.change(bar, None, delete),
            None => self.atomically(delete),
        }
    }

    /// VOD `vod_id`'s marks (its own clip's), in time order.
    pub fn marks(&self, vod_id: i64) -> Result<Vec<Mark>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, vod_id, kind, at, text, {MARK_DETAIL_COLUMNS} FROM marks
             WHERE clip_id = (SELECT id FROM clips WHERE whole_of = ?1)
             ORDER BY at, id"
        ))?;
        let rows = stmt.query_map([vod_id], |r| {
            Ok(Mark {
                id: r.get(0)?,
                vod_id: r.get(1)?,
                kind: r.get(2)?,
                start: Flicks(r.get(3)?).seconds(),
                text: r.get(4)?,
                detail: mark_detail(r, 5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Puts a mark on VOD `vod_id`'s own clip at `start` seconds of the VOD,
    /// if that's within it (`clips::check_mark`). It has a key of its own
    /// (`MarkDetail::imported_as`), like no import's, so its copies in clips
    /// are known for its wherever it's moved.
    pub fn add_mark(&self, vod_id: i64, kind: &str, start: f64, text: Option<&str>) -> Result<Mark> {
        let clip = self.vod_clip(vod_id)?.context("That VOD is gone.")?;
        crate::clips::check_mark(start, self.vod_duration(vod_id)?).map_err(anyhow::Error::msg)?;
        let at = Flicks::from_seconds(start);
        let key = self.conn.query_row("SELECT 'made ' || lower(hex(randomblob(8)))", [], |r| r.get(0))?;
        let detail = MarkDetail { imported_as: Some(key), ..MarkDetail::default() };
        let id = self.change(clip, None, |db| db.insert_mark_with(clip, vod_id, kind, at, text, &detail))?;
        Ok(Mark { id, vod_id, kind: kind.into(), start: at.seconds(), text: text.map(Into::into), detail })
    }

    /// Inserts a mark of VOD `vod_id` on clip `clip` at `at`; its id.
    pub(crate) fn insert_mark(
        &self,
        clip: i64,
        vod_id: i64,
        kind: &str,
        at: Flicks,
        text: Option<&str>,
    ) -> Result<i64> {
        self.insert_mark_with(clip, vod_id, kind, at, text, &MarkDetail::default())
    }

    /// Inserts a mark as `insert_mark` does, with `detail`; its id.
    pub(crate) fn insert_mark_with(
        &self,
        clip: i64,
        vod_id: i64,
        kind: &str,
        at: Flicks,
        text: Option<&str>,
        detail: &MarkDetail,
    ) -> Result<i64> {
        self.insert_mark_in("marks", clip, vod_id, kind, at, text, detail)
    }

    /// Inserts a mark as `insert_mark_with` does, in `table`: `marks`, or
    /// `removed_marks` for one removed from the clip; its id there.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn insert_mark_in(
        &self,
        table: &str,
        clip: i64,
        vod_id: i64,
        kind: &str,
        at: Flicks,
        text: Option<&str>,
        detail: &MarkDetail,
    ) -> Result<i64> {
        self.conn.execute(
            &format!(
                "INSERT INTO {table} (clip_id, vod_id, kind, at, text, end_at, category, note, source, people, icon,
                    imported_as, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)"
            ),
            params![
                clip,
                vod_id,
                kind,
                at.0,
                text,
                detail.end.map(|e| Flicks::from_seconds(e).0),
                detail.category,
                detail.note,
                detail.source,
                (!detail.cast.is_empty()).then(|| serde_json::to_string(&detail.cast)).transpose()?,
                detail.icon,
                detail.imported_as,
                now()
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Runs `f` on mark `id` as a change to the clip it's on; false, and
    /// nothing done, if it's gone.
    fn change_mark(&self, id: i64, f: impl FnOnce(&Db) -> Result<()>) -> Result<bool> {
        let clip = self.conn.query_row("SELECT clip_id FROM marks WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        let Some(clip) = clip else { return Ok(false) };
        self.change(clip, None, f)?;
        Ok(true)
    }

    /// Sets mark `id`'s title or note (none, if None); false if it's gone.
    pub fn set_mark_text(&self, id: i64, text: Option<&str>) -> Result<bool> {
        self.change_mark(id, |db| {
            // An imported mark changed here is the user's: a later import leaves it.
            db.conn.execute("UPDATE marks SET text = ?2, source = ?3 WHERE id = ?1", params![id, text, USER_MARK])?;
            Ok(())
        })
    }

    /// Keeps on mark `id` which of its VOD's it is, if it has none kept
    /// (made or copied before they were): once it's moved, its moment no
    /// longer says. Nor would it for the copies of a VOD's own that have none,
    /// in any clip: they keep it too, as they're read already (`COPY_OF`), so
    /// that's no change to those clips. Part of a change to its own clip.
    pub(crate) fn keep_key(&self, id: i64) -> Result<()> {
        self.conn.execute(
            &format!(
                "UPDATE marks AS m SET imported_as = {COPY_OF}
                 WHERE m.imported_as IS NULL AND m.kind != 'cut'
                   AND EXISTS (SELECT 1 FROM marks o JOIN clips c ON c.id = o.clip_id
                               WHERE o.id = ?1 AND c.whole_of = m.vod_id AND o.clip_id != m.clip_id
                                 AND o.kind = m.kind AND o.at = m.at)"
            ),
            [id],
        )?;
        self.conn.execute(
            &format!(
                "UPDATE marks AS m SET imported_as = coalesce({COPY_OF},
                     CASE WHEN EXISTS (SELECT 1 FROM clips c WHERE c.id = m.clip_id AND c.whole_of IS NOT NULL)
                          THEN m.kind || ' ' || m.at END)
                 WHERE m.id = ?1 AND m.kind != 'cut'"
            ),
            [id],
        )?;
        Ok(())
    }

    /// Moves mark `id` to `start` seconds of its VOD, if that's within it
    /// (`clips::check_mark`), a highlight whole (`put_mark_at`); false if it's
    /// gone.
    pub fn move_mark(&self, id: i64, start: f64) -> Result<bool> {
        let vod = self.conn.query_row("SELECT vod_id FROM marks WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        let Some(vod) = vod else { return Ok(false) };
        crate::clips::check_mark(start, self.vod_duration(vod)?).map_err(anyhow::Error::msg)?;
        self.change_mark(id, |db| db.put_mark_at(id, vod, start, 0.0))
    }

    /// Puts mark `id` on moment `at` (seconds) of VOD `vod_id`, the user's from
    /// then on, as they moved it there. An imported highlight goes whole, its
    /// end as far after it as it was: it stops where its end meets the VOD's,
    /// if the VOD's length is known (0 isn't one: `clips::check_mark`), though
    /// not before `from`, where what it's put in begins. One past the VOD's end
    /// already goes no further on. An end that isn't after its start (0.7.3
    /// left it behind) stays where it is, so moving the mark back before it
    /// mends it. Put on another VOD (not another stretch kept of its own), it's no
    /// copy of one of that VOD's.
    pub(crate) fn put_mark_at(&self, id: i64, vod_id: i64, at: f64, from: f64) -> Result<()> {
        let (in_vod, was, mut end): (i64, i64, Option<i64>) =
            self.conn.query_row("SELECT vod_id, at, end_at FROM marks WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        let mut at = Flicks::from_seconds(at).0;
        if let Some(length) = end.map(|end| end - was).filter(|&length| length > 0) {
            if let Some(duration) = self.vod_duration(vod_id)?.filter(|&d| d > 0.0) {
                let from = Flicks::from_seconds(from).0;
                let least = if in_vod == vod_id { from.max(was) } else { from };
                at = at.min(least.max(Flicks::from_seconds(duration).0 - length));
            }
            end = Some(at + length);
        }
        self.keep_key(id)?;
        self.conn.execute(
            "UPDATE marks SET vod_id = ?2, at = ?3, end_at = ?4, source = ?5,
                 imported_as = CASE WHEN ?6 THEN imported_as END
             WHERE id = ?1",
            params![id, vod_id, at, end, USER_MARK, self.first_vod(in_vod)? == self.first_vod(vod_id)?],
        )?;
        Ok(())
    }

    /// The document mark `id` is in, if it's there: its VOD's (the VOD's own
    /// clip) or an edit's.
    pub fn mark_doc(&self, id: i64) -> Result<Option<MarkDoc>> {
        Ok(self
            .conn
            .query_row(
                "SELECT m.clip_id, c.whole_of FROM marks m JOIN clips c ON c.id = m.clip_id WHERE m.id = ?1",
                [id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
            )
            .optional()?
            .map(|(clip, vod)| match vod {
                Some(vod) => MarkDoc::Vod(vod),
                None => MarkDoc::Edit(clip),
            }))
    }

    /// VOD `vod_id`'s marks, to be put back later with `restore_marks` (for undo).
    pub fn mark_states(&self, vod_id: i64) -> Result<Vec<MarkState>> {
        Ok(self
            .marks(vod_id)?
            .into_iter()
            .map(|m| MarkState { kind: m.kind, start: m.start, text: m.text, detail: m.detail })
            .collect())
    }

    /// Makes VOD `vod_id`'s marks those of `marks`, each under the id it has
    /// (`put_back_marks`).
    pub fn restore_marks(&self, vod_id: i64, marks: &[MarkState]) -> Result<()> {
        let clip = self.vod_clip(vod_id)?.context("That VOD is gone.")?;
        let marks: Vec<MarkAt> = marks
            .iter()
            .map(|m| MarkAt {
                vod_id,
                kind: m.kind.clone(),
                at: Flicks::from_seconds(m.start),
                text: m.text.clone(),
                detail: m.detail.clone(),
            })
            .collect();
        self.change(clip, None, |db| db.put_back_marks(clip, &marks))
    }

    /// Deletes mark `id`; nothing if it's gone. In a clip other than the
    /// VOD's own, a copy of one of the VOD's chapters or highlights is kept
    /// as removed from the clip (`removed_marks`), once: the VOD's stays as it
    /// was, and doesn't come again with more of its footage.
    pub fn delete_mark(&self, id: i64) -> Result<()> {
        self.change_mark(id, |db| {
            db.keep_key(id)?;
            db.conn.execute(
                &format!(
                    "INSERT INTO removed_marks ({MARK_COLUMNS}) SELECT {MARK_COLUMNS} FROM marks AS m
                     WHERE id = ?1 AND imported_as IS NOT NULL
                       AND clip_id IN (SELECT id FROM clips WHERE whole_of IS NULL)
                       AND NOT EXISTS (SELECT 1 FROM removed_marks r WHERE r.clip_id = m.clip_id
                                         AND r.vod_id = m.vod_id AND r.imported_as = m.imported_as)"
                ),
                [id],
            )?;
            db.conn.execute("DELETE FROM marks WHERE id = ?1", [id])?;
            Ok(())
        })?;
        Ok(())
    }

    /// Deletes mark `id`, just made by mistake: it's a copy of none, wherever
    /// it was put. Nothing if it's gone.
    pub fn cancel_mark(&self, id: i64) -> Result<()> {
        self.change_mark(id, |db| {
            db.conn.execute("DELETE FROM marks WHERE id = ?1", [id])?;
            Ok(())
        })?;
        Ok(())
    }

    /// Runs `f`'s writes as one transaction: all of them happen, or none do.
    /// Inside another, it's part of that one.
    pub fn atomically<T>(&self, f: impl FnOnce(&Db) -> Result<T>) -> Result<T> {
        if !self.conn.is_autocommit() {
            return f(self);
        }
        let all = || {
            // A test's disk may be full (`Disk::Full`).
            #[cfg(any(test, feature = "testkit"))]
            crate::testkit::library::room_to_write(&self.files)?;
            let tx = self.conn.unchecked_transaction()?;
            self.revised.borrow_mut().clear();
            let out = f(self)?;
            tx.commit()?;
            Ok(out)
        };
        all().inspect_err(|e: &anyhow::Error| self.conn.failed(e.chain().any(disk_refused)))
    }

    /// VOD `id`'s frame rate, once its video has been read (`set_rate`).
    pub fn rate(&self, id: i64) -> Result<Option<Rate>> {
        let row = self
            .conn
            .query_row("SELECT fps_num, fps_den FROM vods WHERE id = ?1", [id], |r| {
                Ok((r.get::<_, Option<u32>>(0)?, r.get::<_, Option<u32>>(1)?))
            })
            .optional()?;
        Ok(row.and_then(|(num, den)| Some(Rate::new(num?, den?))).filter(|r| r.num > 0 && r.den > 0))
    }

    /// Records VOD `id`'s frame rate, as read from its video (None: sound
    /// alone). Already known, as at each opening but the first, nothing is
    /// written (`changes`).
    pub fn set_rate(&self, id: i64, rate: Option<Rate>) -> Result<()> {
        let known = params![id, rate.map(|r| r.num), rate.map(|r| r.den)];
        if self.changes("id = ?1 AND (fps_num IS NOT ?2 OR fps_den IS NOT ?3)", known)? {
            self.conn.execute("UPDATE vods SET fps_num = ?2, fps_den = ?3 WHERE id = ?1", known)?;
        }
        Ok(())
    }

    /// Whether there's a VOD `like` this. Asked before a change that mostly
    /// has nothing to change: an UPDATE that changes nothing waits its turn to
    /// write all the same, up to `TURN` on a disk that doesn't answer, with
    /// whoever has the library locked behind it. A read never waits.
    fn changes(&self, like: &str, values: &[&dyn rusqlite::ToSql]) -> Result<bool> {
        let sql = format!("SELECT EXISTS (SELECT 1 FROM vods WHERE {like})");
        Ok(self.conn.query_row(&sql, values, |r| r.get(0))?)
    }

    /// Records how long VOD `id` is, whose length wasn't known, as its file
    /// says now; whether it wasn't. If the file has a `picture`, it's not
    /// known any more to have none (`thumb`): without a length none was taken.
    pub fn set_length(&self, id: i64, length: f64, picture: bool) -> Result<bool> {
        let sql = "UPDATE vods SET duration = ?2, thumb = CASE WHEN ?3 THEN nullif(thumb, '') ELSE thumb END
                   WHERE id = ?1 AND duration IS NULL";
        Ok(self.conn.execute(sql, params![id, length, picture])? > 0)
    }

    /// The id the next VOD added is given (`MIGRATE_V14`): no VOD of this
    /// library, there or removed, has had one as high.
    pub fn next_vod_id(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT next FROM vod_ids", [], |r| r.get(0))?)
    }

    /// The id the next clip made is given (`MIGRATE_V42`): no clip of this
    /// library, there or deleted, has had one as high.
    pub fn next_clip_id(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT next FROM clip_ids", [], |r| r.get(0))?)
    }

    /// The id to give a VOD being added, `platform`'s `platform_id`: the next
    /// one, past any a file has for a name already in the home it's to have
    /// (`homes::source_folder`), in the shared one, where a version from before
    /// 0.7.5 keeps its video, or among the work files. Such a file is someone's
    /// own, put in that folder, or left of a VOD of another copy of the
    /// library: a download would take it for the VOD's video, finished, and a
    /// video copied into place would replace it. Past any whose home is named
    /// for it and there already, too: the VOD would have that one's picture.
    pub(crate) fn id_for_vod(&self, platform: &str, platform_id: &str) -> Result<i64> {
        let sql = "SELECT max(next, (SELECT coalesce(max(id), 0) + 1 FROM vods)) FROM vod_ids";
        let mut id: i64 = self.conn.query_row(sql, [], |r| r.get(0))?;
        let mut taken = crate::pipeline::numbered(&self.files.shared().media());
        taken.extend(crate::pipeline::numbered(&self.files.work()));
        let own = |id| self.files.source_home(id, platform, platform_id).media();
        while taken.contains(&id)
            || self.files.has_row_folder(id, platform, platform_id)
            || crate::pipeline::numbered(&own(id)).contains(&id)
        {
            id += 1;
        }
        Ok(id)
    }

    /// The file VOD `id` plays from here, if any: its file on this computer,
    /// or else the video kept for it.
    pub fn playable_path(&self, id: i64) -> Result<Option<String>> {
        let sql = "SELECT source_path, received_ext FROM vods WHERE id = ?1";
        let row: Option<(Option<String>, Option<String>)> =
            self.conn.query_row(sql, [id], |r| Ok((r.get(0)?, ext_of(r.get(1)?)))).optional()?;
        match row {
            Some((_, Some(ext))) => Ok(Some(shown(&self.files.source_received(id, &ext)))),
            Some((Some(source), None)) => Ok(Some(source)),
            Some((None, None)) => self.media_path(id),
            None => Ok(None),
        }
    }

    /// VOD `id`'s kept video (see `Vod::media`).
    pub fn media_path(&self, id: i64) -> Result<Option<String>> {
        let sql = "SELECT video_ext, media_path FROM vods WHERE id = ?1";
        let row: Option<(Option<String>, Option<String>)> =
            self.conn.query_row(sql, [id], |r| Ok((ext_of(r.get(0)?), r.get(1)?))).optional()?;
        let Some((Some(ext), old)) = row else { return Ok(None) };
        Ok(Some(moved_or_built(&self.files, self.files.source_video(id, &ext), old, Home::media)))
    }

    /// VOD `id`'s kept video where its row's old column says it is, if that's
    /// in the shared folder, known as kept or not (`media_path`).
    pub(crate) fn video_in_shared(&self, id: i64) -> Result<Option<PathBuf>> {
        let sql = "SELECT media_path FROM vods WHERE id = ?1";
        let old: Option<String> = self.conn.query_row(sql, [id], |r| r.get(0)).optional()?.flatten();
        Ok(old.filter(|old| in_shared(&self.files, old, Home::media)).map(PathBuf::from))
    }

    /// What VOD `id`'s `video_left` is to say as it lets go of its kept
    /// video, if that isn't in its place (`VideoLeft::Moved`).
    pub(crate) fn moved_left(&self, id: i64) -> Result<Option<String>> {
        let Some(file) = self.video_in_shared(id)? else { return Ok(None) };
        let ext = ext_of(file.extension().and_then(|e| e.to_str()).map(str::to_owned));
        let in_place = ext.is_some_and(|ext| self.files.source_video(id, &ext) == file);
        let name = file.file_name().and_then(|name| name.to_str()).filter(|_| !in_place);
        Ok(name.map(|name| format!("/{name}")))
    }

    /// Records VOD `id`'s kept video, at `path` (`Paths::source_video`), or
    /// that it has none: the one it had is to be deleted (`VideoLeft`), and
    /// what a download of it under way makes stays known as its. What another
    /// app has of the one it had (`given::Given`) is still so. No app has a
    /// new one; but where one has a name of the one before, and a name there
    /// looks the same as the new one, they couldn't be told apart, and it's as
    /// if it had this one's.
    pub fn set_media_path(&self, id: i64, path: Option<&str>) -> Result<()> {
        let ext = path.map(|p| built_ext(p, |ext| self.files.source_video(id, ext))).transpose()?;
        let moved = if path.is_none() { self.moved_left(id)? } else { None };
        let alike = path.is_some_and(|p| !crate::given::names_of(&self.files, id, Path::new(p)).is_empty());
        // The full path too, for 0.7.1 opening this library (`library`).
        // Kept, it's no longer one to download (`set_video_wanted`).
        self.conn.execute(
            "UPDATE vods SET video_ext = ?2, media_path = ?3,
                 video_left = CASE WHEN ?2 IS NULL THEN coalesce(?4,
                     iif(video_left LIKE '*%', '*' || coalesce(video_ext, substr(video_left, 2)),
                         coalesce(video_ext, video_left))) END,
                 video_given = CASE WHEN ?2 IS NULL OR video_given NOT IN ('*', '-') THEN video_given
                                    WHEN video_given IS NOT NULL THEN CASE WHEN ?5 THEN '*' ELSE '-' END END,
                 video_height = CASE WHEN ?2 IS NULL THEN video_height END WHERE id = ?1",
            params![id, ext, path, moved, alike],
        )?;
        // Here now: gone later, it was deleted (`gone::is_gone`).
        if let Some(path) = path {
            crate::gone::note(Path::new(path));
        }
        Ok(())
    }

    /// VOD `id` is `seconds` long, by a file of all of its video, if that's
    /// longer than was known: a site gives a length in whole seconds, up to a
    /// second or so short, and what's past it can't be marked or clipped.
    /// Never shorter. Not for a VOD that's a file on this computer, whose
    /// length is that file's (`correct_length`), nor a kept stretch, which is as long as was
    /// asked for (`add_realized`). Whether it changed; each opening asks, and
    /// mostly nothing does (`changes`).
    pub fn lengthen(&self, id: i64, seconds: Option<f64>) -> Result<bool> {
        let longer = "id = ?1 AND ?2 > coalesce(duration, 0) AND platform NOT IN ('local', 'realized')";
        let sql = format!("UPDATE vods SET duration = ?2 WHERE {longer}");
        Ok(self.changes(longer, params![id, seconds])? && self.conn.execute(&sql, params![id, seconds])? > 0)
    }

    /// VOD `id`, sound alone in a file on this computer, is `seconds` long, by
    /// all of it read (`local::counted_length`): a version before 0.7.5 took
    /// ffmpeg's guess, shorter or longer. What's marked, clipped or transcribed
    /// past a new end stays. Whether it changed (`lengthen`).
    pub fn correct_length(&self, id: i64, seconds: f64) -> Result<bool> {
        let other = "id = ?1 AND duration IS NOT ?2 AND platform = 'local'";
        let sql = format!("UPDATE vods SET duration = ?2 WHERE {other}");
        Ok(self.changes(other, params![id, seconds])? && self.conn.execute(&sql, params![id, seconds])? > 0)
    }

    /// VODs an older version gave a length of 0 have none (`add_vod`).
    pub fn clear_zero_lengths(&self) -> Result<()> {
        self.conn.execute("UPDATE vods SET duration = NULL WHERE duration <= 0", [])?;
        Ok(())
    }

    /// The whole video that's VOD `id`'s though it doesn't say it has it.
    pub fn video_left(&self, id: i64) -> Result<Option<VideoLeft>> {
        let sql = "SELECT video_left FROM vods WHERE id = ?1";
        let left: Option<String> = self.conn.query_row(sql, [id], |r| r.get(0)).optional()?.flatten();
        let Some(left) = left else { return Ok(None) };
        if let Some(name) = left.strip_prefix('/') {
            // (A library someone else made may say any path.)
            let is_name = Path::new(name).file_name().is_some_and(|n| n == name);
            return Ok(is_name.then(|| VideoLeft::Moved(name.into())));
        }
        Ok(match left.strip_prefix('*') {
            Some(placed) => Some(VideoLeft::Downloading(ext_of(Some(placed.into())))),
            None => ext_of(Some(left)).map(VideoLeft::Deleting),
        })
    }

    /// VOD `id`'s video is about to download: the whole file that makes is
    /// its (`pipeline::claim_media`). With `ext`, it's about to be put in its
    /// place, with that extension: the one there is its too. One of its that
    /// itself went to another app (`given::Given::File`) isn't there any more,
    /// or it would be refused.
    pub(crate) fn claim_video(&self, id: i64, ext: Option<&str>) -> Result<()> {
        let left = format!("*{}", ext.unwrap_or_default());
        self.conn.execute(
            "UPDATE vods SET video_left = ?2,
                 video_given = CASE WHEN video_given = '*' THEN '*' WHEN video_given IS NOT NULL THEN '-' END
             WHERE id = ?1",
            params![id, left],
        )?;
        Ok(())
    }

    /// No whole video is VOD `id`'s but the one it says it has.
    pub(crate) fn release_video(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE vods SET video_left = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The VODs with a `video_left`, but not those gone, whose erasure sees
    /// to theirs.
    pub(crate) fn videos_left(&self) -> Result<Vec<i64>> {
        let mut stmt =
            self.conn.prepare("SELECT id FROM vods WHERE video_left IS NOT NULL AND gone = 0 ORDER BY id")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The files on this computer that VODs were added from.
    pub(crate) fn source_paths(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT source_path FROM vods WHERE source_path IS NOT NULL")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// VOD `id`'s site has muted `stretches` of it (`Vod::muted`). Whether
    /// that's news.
    pub fn set_muted(&self, id: i64, stretches: &[(f64, f64)]) -> Result<bool> {
        let muted = if stretches.is_empty() { None } else { Some(serde_json::to_string(stretches)?) };
        let changed =
            self.conn.execute("UPDATE vods SET muted = ?2 WHERE id = ?1 AND muted IS NOT ?2", params![id, muted])?;
        Ok(changed > 0)
    }

    /// VOD `id`'s whole video is asked to download at most `height` tall
    /// ("Keep video"); None: that download is over (done, stopped or
    /// failed). A quit leaves it asked, for the next start (`wanted_videos`).
    pub fn set_video_wanted(&self, id: i64, height: Option<u32>) -> Result<()> {
        self.conn.execute("UPDATE vods SET video_height = ?2 WHERE id = ?1", params![id, height])?;
        Ok(())
    }

    /// The VODs whose whole video was asked for and isn't in yet, each with
    /// the height asked (`set_video_wanted`), in the library's order: only
    /// those in its list, and not gone (one taken out of it is erased). One
    /// may still have a video, whose file was missing as it was asked again.
    pub fn wanted_videos(&self) -> Result<Vec<(i64, u32)>> {
        let mut stmt = self.conn.prepare(
            "SELECT v.id, v.video_height FROM vods v JOIN vod_order o ON o.vod_id = v.id
             WHERE v.video_height IS NOT NULL AND v.gone = 0
             ORDER BY o.position, v.id DESC",
        )?;
        Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// VOD `id`'s whole audio: downloaded to transcribe it, or else the file
    /// it plays from (its own, or its kept video), which holds it.
    pub fn audio_path(&self, id: i64) -> Result<Option<String>> {
        let ext: Option<String> =
            self.conn.query_row("SELECT audio_ext FROM vods WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        match ext_of(ext) {
            Some(ext) => Ok(Some(shown(&self.files.source_audio(id, &ext)))),
            None => self.playable_path(id),
        }
    }

    /// Records where VOD `id`'s file on this computer is: outside the
    /// library, the only path it keeps.
    pub fn set_source_path(&self, id: i64, path: &str) -> Result<()> {
        self.conn.execute("UPDATE vods SET source_path = ?2, received_ext = NULL WHERE id = ?1", params![id, path])?;
        Ok(())
    }

    /// Adds file `info`, just received from another app's drop at `info.url`
    /// (in `Paths::received_incoming`), as a new VOD, never one already
    /// there: the name it arrived under is free again once it's renamed for its VOD
    /// (`set_received`), and the next drop may be given it. So its identity
    /// is "received:<id>", which no file's path is, and its url the path
    /// it's kept at (`Paths::source_received`); till it's moved there it
    /// plays where it arrived (`source_path`).
    pub fn add_received(&self, info: &VodInfo) -> Result<Vod> {
        let arrived = info.url.clone();
        // Under an identity no row keeps past this transaction, so none is found.
        let info = VodInfo { platform_id: format!("received:{arrived}"), ..info.clone() };
        self.atomically(|db| {
            let (vod, _) = db.add_vod(&info)?;
            let ext = Path::new(&arrived).extension().map(|e| e.to_string_lossy().into_owned());
            let url = ext.map_or_else(|| arrived.clone(), |ext| shown(&db.files.source_received(vod.id, &ext)));
            db.conn.execute(
                "UPDATE vods SET platform_id = ?2, url = ?3, source_path = ?4, received_ext = NULL WHERE id = ?1",
                params![vod.id, format!("received:{}", vod.id), url, arrived],
            )?;
            Ok(db.vod(vod.id)?.expect("just added"))
        })
    }

    /// Records that VOD `id`'s file is the app's own copy, received from
    /// another app's drop, at `path` (`Paths::source_received`).
    pub fn set_received(&self, id: i64, path: &str) -> Result<()> {
        let ext = built_ext(path, |ext| self.files.source_received(id, ext))?;
        let sql = "UPDATE vods SET source_path = ?3, received_ext = ?2 WHERE id = ?1";
        self.conn.execute(sql, params![id, ext, path])?;
        Ok(())
    }

    /// Forgets VOD `id`'s file on this computer, received from another app's
    /// drop and deleted (`library::delete_received`): the name it had is
    /// free for the next file received, which isn't this VOD's.
    pub fn forget_received(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE vods SET source_path = NULL, received_ext = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Records VOD `id`'s whole audio at `path`: downloaded
    /// (`Paths::source_audio`), or its own file or kept video, which are
    /// known already and so not recorded (`audio_path` gives them); or that
    /// it has none downloaded.
    pub fn set_audio_path(&self, id: i64, path: Option<&str>) -> Result<()> {
        let own = match path {
            Some(p) => self.playable_path(id)?.as_deref() == Some(p),
            None => false,
        };
        let path = path.filter(|_| !own);
        let ext = path.map(|p| built_ext(p, |ext| self.files.source_audio(id, ext))).transpose()?;
        self.conn.execute("UPDATE vods SET audio_ext = ?2, audio_path = ?3 WHERE id = ?1", params![id, ext, path])?;
        Ok(())
    }

    /// Where the library's files are.
    pub fn files(&self) -> &crate::Paths {
        &self.files
    }

    /// How far transcription got: the end of the last indexed segment.
    pub fn transcribed_until(&self, vod_id: i64) -> Result<f64> {
        Ok(self
            .conn
            .query_row("SELECT coalesce(max(end), 0) FROM segments WHERE vod_id = ?1", [vod_id], |r| r.get(0))?)
    }

    /// Names VOD `id`'s picture (`Vod::thumb`); false if there's no such VOD
    /// (erased meanwhile).
    pub fn set_thumb(&self, id: i64, thumb: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE vods SET thumb = ?2 WHERE id = ?1", params![id, thumb])? > 0)
    }

    pub fn set_note(&self, id: i64, note: Option<&str>) -> Result<()> {
        self.conn.execute("UPDATE vods SET note = ?2 WHERE id = ?1", params![id, note])?;
        Ok(())
    }

    /// Deletes up to `limit` of VOD `vod_id`'s chat messages and transcript
    /// segments; how many it deleted, 0 when there are none left. A VOD with a
    /// busy chat has a hundred thousand rows and more: about half a second to
    /// erase (a few ms a thousand), so they go a part at a time, letting
    /// everything else use the library in between.
    pub fn delete_some_of(&self, vod_id: i64, limit: usize) -> Result<usize> {
        let chat = self.clear_some_chat(vod_id, limit)?;
        if chat > 0 {
            return Ok(chat);
        }
        // Segments cost more each, with their words: a third as many at a time.
        self.clear_some_segments(vod_id, (limit / 3).max(1))
    }

    /// How many of VOD `vod_id`'s chat messages and transcript segments are
    /// left to erase (`delete_some_of`): how far an erasure is.
    pub fn erase_left(&self, vod_id: i64) -> Result<usize> {
        let count = |table: &str| -> Result<usize> {
            let sql = format!("SELECT count(*) FROM {table} WHERE vod_id = ?1");
            Ok(self.conn.query_row(&sql, [vod_id], |r| r.get::<_, i64>(0))? as usize)
        };
        Ok(count("chat")? + count("segments")?)
    }

    /// Rewrites both search indexes without the entries of rows deleted
    /// since (`tidy_index`), and empties the WAL of the old pages: a VOD's
    /// words gone from the files, with its row (`delete_vod`) or without.
    pub fn tidy_indexes(&self) -> Result<()> {
        self.tidy_index("chat_fts")?;
        self.tidy_index("segments_fts")?;
        self.empty_log()
    }

    /// Copies what was changed into the main file and empties the WAL, which
    /// still holds the pages from before: after `tidy`.
    pub fn empty_log(&self) -> Result<()> {
        // A read on another connection at the time keeps it from finishing,
        // so it's tried a few times. No other write gets its turn while it
        // waits, and a search can read for a minute, so it's given up after
        // `SHORT_TURN` in all: the log is emptied some other time. No change
        // is lost with that, so it's not for `gave_up` to say.
        const TIMES: u32 = 5;
        let gave_up = self.gave_up();
        self.within(SHORT_TURN / TIMES, |db| {
            for _ in 0..TIMES {
                let busy: i64 = db.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).unwrap_or(1);
                if busy == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(())
        })?;
        self.conn.waits.gave_up.store(gave_up, Ordering::SeqCst);
        Ok(())
    }

    /// Deletes up to `limit` of VOD `vod_id`'s chat messages; how many, 0 when
    /// none are left (a part at a time: see `delete_some_of`, `LibraryChat::clear`).
    pub fn clear_some_chat(&self, vod_id: i64, limit: usize) -> Result<usize> {
        self.clear_some("chat", vod_id, limit)
    }

    /// Deletes up to `limit` of VOD `vod_id`'s transcript segments; how many, 0
    /// when none are left (a part at a time: see `delete_some_of`).
    pub fn clear_some_segments(&self, vod_id: i64, limit: usize) -> Result<usize> {
        self.clear_some("segments", vod_id, limit)
    }

    /// Deletes up to `limit` of VOD `vod_id`'s rows in `table` (one of the two above).
    fn clear_some(&self, table: &str, vod_id: i64, limit: usize) -> Result<usize> {
        let sql = format!("DELETE FROM {table} WHERE id IN (SELECT id FROM {table} WHERE vod_id = ?1 LIMIT ?2)");
        Ok(self.conn.execute(&sql, params![vod_id, limit as i64])?)
    }

    /// Rewrites search index `index` ("chat_fts" or "segments_fts") without
    /// the entries of rows deleted since, which otherwise stay in the file
    /// (secure_delete then zeroes the pages they were on). Only after rows are
    /// deleted: rows added since the last time have it all rewritten too,
    /// every VOD's. A part at a time, so another connection (a
    /// transcription's) can write in between; what waits for this one can't
    /// (`tidy`).
    pub(crate) fn tidy_index(&self, index: &str) -> Result<()> {
        in_parts(|begun| self.tidy_part(index, begun))
    }

    /// Rewrites about `TIDY_PART` pages of search index `index`, going on from
    /// the parts before if it has `begun`: false once there's nothing left to.
    fn tidy_part(&self, index: &str, begun: bool) -> Result<bool> {
        if !begun {
            // What's saved between the parts (another VOD's chat) adds pieces
            // to the index, and FTS5 looks at the most pieces on one level
            // alone: of itself it merges four, so with two or three new ones
            // it'd find nothing to do, the old words half taken out. The
            // index keeps this, and it's harmless: only this merges by it.
            self.conn.execute(&format!("INSERT INTO {index} ({index}, rank) VALUES ('usermerge', 2)"), [])?;
        }
        // FTS5's 'optimize' in parts, as its documentation has it: a negative
        // count first, for the index as it is now, then positive ones till one
        // changes nothing, which counts as fewer than two rows changed.
        let pages = if begun { TIDY_PART } else { -TIDY_PART };
        let before = self.conn.total_changes();
        self.conn.execute(&format!("INSERT INTO {index} ({index}, rank) VALUES ('merge', ?1)"), [pages])?;
        Ok(self.conn.total_changes() - before >= 2)
    }

    /// Removes VOD `id`, once its chat and transcript are erased
    /// (`delete_some_of`) and out of the search indexes (`tidy`). Any left, or
    /// saved since by a fetch or a transcription finishing, go with it, and
    /// the indexes are tidied here.
    pub fn delete_vod(&self, id: i64) -> Result<()> {
        let left = self.erase_left(id)? > 0;
        self.conn.execute("DELETE FROM vods WHERE id = ?1", [id])?;
        if left { self.tidy_indexes() } else { self.empty_log() }
    }

    /// The VODs removed whose files haven't been looked for since
    /// (`library::finish_removed`).
    pub(crate) fn removed_vods(&self) -> Result<Vec<RemovedVod>> {
        let mut stmt = self.conn.prepare("SELECT id, folder, video_ext, received_ext FROM removed_vods ORDER BY id")?;
        let removed = stmt.query_map([], |r| {
            let (video_ext, received_ext) = (ext_of(r.get(2)?), ext_of(r.get(3)?));
            Ok(RemovedVod { id: r.get(0)?, folder: r.get(1)?, video_ext, received_ext })
        })?;
        Ok(removed.collect::<rusqlite::Result<_>>()?)
    }

    /// Nothing is left of removed VOD `id`'s files.
    pub(crate) fn forget_removed(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM removed_vods WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_segments(&self, vod_id: i64) -> Result<()> {
        if self.conn.execute("DELETE FROM segments WHERE vod_id = ?1", [vod_id])? > 0 {
            // The old transcript's words, out of the index too.
            self.tidy_index("segments_fts")?;
        }
        Ok(())
    }

    pub fn insert_segments(&mut self, vod_id: i64, segments: &[Segment]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt =
                tx.prepare(&format!("INSERT INTO segments ({SEGMENT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"))?;
            for s in segments {
                // A transcription names no speaker.
                let speaker: Option<&str> = None;
                stmt.execute(params![vod_id, s.start, s.end, s.text, serde_json::to_string(&s.words)?, speaker])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// VOD `vod_id`'s lines as (start, end, text), without the per-word
    /// timings that `segments` also parses: what the transcript view needs.
    pub fn lines(&self, vod_id: i64) -> Result<Vec<TranscriptLine>> {
        self.lines_between(vod_id, f64::MIN, None)
    }

    /// VOD `vod_id`'s lines starting from `from` to before `to` (None: on to
    /// the end), as `lines` gives them: the ones a stretch being transcribed
    /// replaces (`replace_segments`), so the view can replace them in turn.
    pub fn lines_between(&self, vod_id: i64, from: f64, to: Option<f64>) -> Result<Vec<TranscriptLine>> {
        let mut stmt = self.conn.prepare(
            "SELECT start, end, text, speaker FROM segments
             WHERE vod_id = ?1 AND start >= ?2 AND (?3 IS NULL OR start < ?3)
             ORDER BY start",
        )?;
        let rows = stmt.query_map(params![vod_id, from, to], |r| {
            Ok(TranscriptLine { start: r.get(0)?, end: r.get(1)?, text: r.get(2)?, speaker: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The words VOD `vod_id`'s transcript has from `start` to `end`.
    pub fn words_between(&self, vod_id: i64, start: f64, end: f64) -> Result<Vec<Word>> {
        let mut stmt = self
            .conn
            .prepare("SELECT words FROM segments WHERE vod_id = ?1 AND end > ?2 AND start < ?3 ORDER BY start")?;
        let mut out = Vec::new();
        for words in stmt.query_map(params![vod_id, start, end], |r| r.get::<_, String>(0))? {
            let words: Vec<Word> = serde_json::from_str(&words?)?;
            out.extend(words.into_iter().filter(|w| w.end > start && w.start < end));
        }
        Ok(out)
    }

    pub fn segments(&self, vod_id: i64) -> Result<Vec<Segment>> {
        self.first_segments(vod_id, None)
    }

    /// The first `most` of VOD `vod_id`'s `segments` (None: all of them).
    pub fn first_segments(&self, vod_id: i64, most: Option<u32>) -> Result<Vec<Segment>> {
        let mut stmt = self
            .conn
            .prepare("SELECT start, end, text, words FROM segments WHERE vod_id = ?1 ORDER BY start LIMIT ?2")?;
        let rows = stmt.query_map(params![vod_id, most.map_or(-1, i64::from)], |r| {
            Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (start, end, text, words) = row?;
            out.push(Segment { start, end, text, words: serde_json::from_str(&words)? });
        }
        Ok(out)
    }

    /// Replaces VOD `vod_id`'s chat with `messages` and records it as fetched.
    pub fn set_chat(&mut self, vod_id: i64, messages: &[ChatMessage]) -> Result<()> {
        self.clear_chat(vod_id)?;
        self.add_chat(vod_id, messages, &[])?;
        self.finish_chat(vod_id)
    }

    /// Where an unfinished fetch of VOD `vod_id`'s chat got to, slice by slice (see `chat::ChatStore`).
    /// None if a version before 0.3.0 has fetched since (it writes `chat_resume`): it cleared the
    /// chat but not the slices, which no longer describe it. Nor while the chat is being cleared,
    /// or was when the app ended (`note_old_chat`).
    pub fn chat_slices(&self, vod_id: i64) -> Result<Option<Vec<f64>>> {
        let row: Option<(Option<String>, Option<f64>)> = self
            .conn
            .query_row("SELECT chat_slices, chat_resume FROM vods WHERE id = ?1", [vod_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        Ok(match row {
            Some((Some(json), None)) => serde_json::from_str(&json).ok(),
            _ => None,
        })
    }

    /// Whether there's an old chat of VOD `vod_id` to clear before one is fetched from the start:
    /// messages, or their words alone, maybe still in the search index. It's noted, in
    /// `chat_resume`, till all of it is cleared (`clear_chat`): the app ending before the words are
    /// out leaves no message to tell by.
    fn note_old_chat(&self, vod_id: i64) -> Result<bool> {
        let noted = self.conn.execute(
            "UPDATE vods SET chat_resume = 0
             WHERE id = ?1 AND (chat_resume IS NOT NULL OR EXISTS (SELECT 1 FROM chat WHERE vod_id = ?1))",
            [vod_id],
        )?;
        Ok(noted > 0)
    }

    /// Forgets VOD `vod_id`'s chat and where a fetch of it got to.
    pub fn clear_chat(&self, vod_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM chat WHERE vod_id = ?1", [vod_id])?;
        self.conn.execute("UPDATE vods SET chat_resume = NULL, chat_slices = NULL WHERE id = ?1", [vod_id])?;
        Ok(())
    }

    /// Forgets VOD `vod_id`'s chat messages from `from` up to `to` (seconds).
    pub fn drop_chat_range(&self, vod_id: i64, from: f64, to: f64) -> Result<()> {
        self.conn
            .execute("DELETE FROM chat WHERE vod_id = ?1 AND time >= ?2 AND time < ?3", params![vod_id, from, to])?;
        Ok(())
    }

    /// Adds `messages` to VOD `vod_id`'s chat and records that its fetch's slices reached `positions`, together.
    pub fn add_chat(&mut self, vod_id: i64, messages: &[ChatMessage], positions: &[f64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        insert_chat(&tx, vod_id, messages)?;
        tx.execute(
            "UPDATE vods SET chat_slices = ?2 WHERE id = ?1",
            params![vod_id, serde_json::to_string(positions)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// VOD `vod_id`'s channel's login and page, where the library has none
    /// yet (a VOD added before it kept them: `MIGRATE_V37`, `MIGRATE_V40`).
    pub fn fill_channel(&self, vod_id: i64, login: Option<&str>, page: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE vods SET channel_login = coalesce(channel_login, ?2), channel_url = coalesce(channel_url, ?3) WHERE id = ?1",
            params![vod_id, login, page],
        )?;
        Ok(())
    }

    /// VOD `vod_id`'s channel's login and page as its site names them now
    /// (`pipeline::refresh_details`): each one named replaces the one kept;
    /// one not named leaves it as it is, never guessed or cleared.
    pub fn refresh_channel(&self, vod_id: i64, login: Option<&str>, page: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE vods SET channel_login = coalesce(?2, channel_login), channel_url = coalesce(?3, channel_url) WHERE id = ?1",
            params![vod_id, login, page],
        )?;
        Ok(())
    }

    /// VOD `vod_id` started at `secs` (Unix seconds), by its chat
    /// (`chat::vod_start`): better than anything else says, so it replaces
    /// it (see `MIGRATE_V33`).
    pub fn set_chat_start(&self, vod_id: i64, secs: f64) -> Result<()> {
        self.conn.execute("UPDATE vods SET started_at = ?2 WHERE id = ?1", params![vod_id, utc_time(secs)])?;
        Ok(())
    }

    /// VOD `vod_id` started at `time` (RFC 3339), by an annotations file:
    /// kept only if nothing better said when (see `MIGRATE_V33`), and only a
    /// time that reads as one.
    pub fn set_start_if_unknown(&self, vod_id: i64, time: &str) -> Result<()> {
        let Some(secs) = crate::chat::parse_time(time) else { return Ok(()) };
        self.conn.execute(
            "UPDATE vods SET started_at = ?2 WHERE id = ?1 AND started_at IS NULL",
            params![vod_id, utc_time(secs)],
        )?;
        Ok(())
    }

    /// The day of the VOD `info` describes, for a name (`2026-10-15`): the one
    /// its stream began on by this computer's clock, when it says when
    /// (`VodInfo::started_at`, or a Kick VOD's id); else the one its site
    /// gives, if any, which is the day in UTC it was put up.
    pub fn stream_day(&self, info: &VodInfo) -> Result<Option<String>> {
        let by_id = || (info.platform == "kick").then(|| crate::kick::uuid_v7_time(&info.platform_id)).flatten();
        let began = info.started_at.as_deref().and_then(crate::chat::parse_time).or_else(by_id);
        let Some(secs) = began else { return Ok(info.published.clone()) };
        // SQLite knows the computer's time zone, for which Rust has nothing.
        Ok(self.conn.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [secs], |r| r.get(0))?)
    }

    /// Records VOD `vod_id`'s chat as fetched in full.
    pub fn finish_chat(&self, vod_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE vods SET chat = 'done', chat_error = NULL, chat_resume = NULL, chat_slices = NULL WHERE id = ?1",
            [vod_id],
        )?;
        Ok(())
    }

    /// VOD `vod_id`'s messages of `kind` (subs, gifts), as (id, message), in time order.
    pub fn chat_of_kind(&self, vod_id: i64, kind: Kind) -> Result<Vec<(i64, ChatMessage)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, time, author, text, amount, event_time FROM chat WHERE vod_id = ?1 AND kind = ?2 ORDER BY time, id",
        )?;
        let rows = stmt.query_map(params![vod_id, kind.as_str()], |r| {
            Ok((
                r.get(0)?,
                ChatMessage {
                    time: r.get(1)?,
                    author: r.get(2)?,
                    color: None,
                    parts: vec![ChatPart::Text { text: r.get(3)? }],
                    kind,
                    amount: r.get(4)?,
                    event_time: r.get(5)?,
                    at: None,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Makes these chat messages plain messages.
    pub fn demote_chat(&self, ids: &[i64]) -> Result<()> {
        // One statement, so one commit: a busy chat can have hundreds.
        self.conn.execute(
            "UPDATE chat SET kind = 'message' WHERE id IN (SELECT value FROM json_each(?1))",
            [serde_json::to_string(ids)?],
        )?;
        Ok(())
    }

    /// Records that VOD `vod_id` has no chat replay (`ChatStatus::None`), that
    /// fetching it failed (`Failed`, with why), or that it should be fetched again (`Pending`).
    pub fn set_chat_status(&self, vod_id: i64, status: ChatStatus, error: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE vods SET chat = ?2, chat_error = ?3 WHERE id = ?1",
            params![vod_id, status.as_str(), error],
        )?;
        Ok(())
    }

    /// Whether VOD `vod_id` is in the library with its chat still to come: not
    /// fetched yet, or failed.
    pub fn awaits_chat(&self, vod_id: i64) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM vods WHERE id = ?1 AND (chat IS NULL OR chat = 'failed'))";
        Ok(self.conn.query_row(sql, [vod_id], |r| r.get(0))?)
    }

    /// VODs whose chat hasn't been fetched (or failed), in library order,
    /// then those out of the list that clips still use, whose chat an edit
    /// shows: not one gone, nor a stretch made a source of its own
    /// (`add_realized`), which is no VOD of its site. Nor one whose fetch
    /// failed: with no row to say so or to stop it from, it would be tried
    /// again at every start (its site may not have it any more).
    pub fn chat_pending(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM vods LEFT JOIN vod_order o ON o.vod_id = vods.id
                 WHERE CASE WHEN o.vod_id IS NOT NULL THEN chat IS NULL OR chat = 'failed'
                            ELSE chat IS NULL AND pieces > 0 AND gone = 0 AND platform != 'realized' END
                 ORDER BY o.position IS NULL, o.position, id DESC",
        )?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// VOD `vod_id`'s chat, oldest first. All of it, which can be a lot: the
    /// transcript view asks for what it shows instead (`chat_windows`).
    pub fn chat(&self, vod_id: i64) -> Result<Vec<ChatLine>> {
        let sql = format!("SELECT {CHAT_LINE} FROM chat WHERE vod_id = ?1 ORDER BY time, id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([vod_id], chat_line_row)?;
        rows.map(|r| r?.into_line()).collect()
    }

    /// For each stretch of VOD `vod_id` (from, to: seconds, the end left out),
    /// its first `cap` messages and how many it has. The transcript view's rows,
    /// each one line and the chat while it was said.
    pub fn chat_windows(&self, vod_id: i64, ranges: &[(f64, f64)], cap: usize) -> Result<Vec<ChatWindow>> {
        let sql = format!(
            "SELECT {CHAT_LINE} FROM chat WHERE vod_id = ?1 AND time >= ?2 AND time < ?3 ORDER BY time, id LIMIT ?4"
        );
        let mut lines = self.conn.prepare(&sql)?;
        let mut count =
            self.conn.prepare("SELECT count(*) FROM chat WHERE vod_id = ?1 AND time >= ?2 AND time < ?3")?;
        let mut out = Vec::with_capacity(ranges.len());
        for &(from, to) in ranges {
            let messages = lines
                .query_map(params![vod_id, from, to, cap as i64], chat_line_row)?
                .map(|r| r?.into_line())
                .collect::<Result<Vec<_>>>()?;
            let total = if messages.len() < cap {
                messages.len() as u32
            } else {
                count.query_row(params![vod_id, from, to], |r| r.get(0))?
            };
            out.push(ChatWindow { messages, total });
        }
        Ok(out)
    }

    /// How many of VOD `vod_id`'s chat messages fall in each of `bins` equal
    /// stretches of its `duration`, for the minimap.
    pub fn chat_histogram(&self, vod_id: i64, duration: f64, bins: usize) -> Result<Vec<u32>> {
        let mut out = vec![0u32; bins];
        if duration <= 0.0 || bins == 0 {
            return Ok(out);
        }
        let mut stmt = self.conn.prepare(
            "SELECT CAST(time * ?2 / ?3 AS INTEGER) AS bin, count(*) FROM chat WHERE vod_id = ?1 GROUP BY bin",
        )?;
        let rows =
            stmt.query_map(params![vod_id, bins as f64, duration], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?)))?;
        for row in rows {
            let (bin, n) = row?;
            out[(bin.max(0) as usize).min(bins - 1)] += n;
        }
        Ok(out)
    }

    /// How many chat messages VOD `vod_id` has.
    pub fn chat_count(&self, vod_id: i64) -> Result<u32> {
        Ok(self.conn.query_row("SELECT count(*) FROM chat WHERE vod_id = ?1", [vod_id], |r| r.get(0))?)
    }

    /// VOD `vod_id`'s subs, gifts and tips, oldest first. Few, next to the rest of chat.
    pub fn chat_events(&self, vod_id: i64) -> Result<Vec<ChatLine>> {
        let sql = format!("SELECT {CHAT_LINE} FROM chat WHERE vod_id = ?1 AND kind != 'message' ORDER BY time, id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([vod_id], chat_line_row)?;
        rows.map(|r| r?.into_line()).collect()
    }

    /// The emotes in VOD `vod_id`'s chat, as (name, image URL), each once.
    pub fn chat_emotes(&self, vod_id: i64) -> Result<Vec<(String, String)>> {
        // Only messages with an emote, by a cheap look at their stored parts.
        let mut stmt = self.conn.prepare("SELECT parts FROM chat WHERE vod_id = ?1 AND parts LIKE '%\"emote\"%'")?;
        let rows = stmt.query_map([vod_id], |r| r.get::<_, String>(0))?;
        let mut seen = std::collections::HashMap::new();
        for parts in rows {
            for part in serde_json::from_str::<Vec<ChatPart>>(&parts?)? {
                if let ChatPart::Emote { name, url } = part {
                    seen.entry(name).or_insert(url);
                }
            }
        }
        let mut out: Vec<_> = seen.into_iter().collect();
        out.sort();
        Ok(out)
    }

    /// The ids and times of VOD `vod_id`'s chat messages that contain any of `terms`, each
    /// a whole word or phrase (an emote by its name), matched as search matches
    /// words: ignoring case and accents. For a timeline layer (see `layers`).
    pub fn chat_matches(&self, vod_id: i64, terms: &[String]) -> Result<Vec<(i64, f64)>> {
        // Terms are alphanumeric only, so quoting them can't inject FTS syntax.
        let phrases: Vec<String> = terms
            .iter()
            .map(|t| crate::transcript::terms(t))
            .filter(|t| !t.is_empty())
            .map(|t| format!("\"{}\"", t.join(" ")))
            .collect();
        if phrases.is_empty() {
            return Ok(Vec::new());
        }
        let (lo, hi) = self.id_range("chat", Some(vod_id))?;
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.time FROM chat_fts f JOIN chat c ON c.id = f.rowid
             WHERE chat_fts MATCH ?1 AND f.rowid BETWEEN ?3 AND ?4 AND c.vod_id = ?2 ORDER BY c.time, c.id",
        )?;
        let found = stmt.query_map(params![phrases.join(" OR "), vod_id, lo, hi], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }

    /// The lowest and highest row ids of VOD `vod_id`'s rows in `table`, or
    /// every id for none. The full-text indexes don't know which VOD a row is
    /// from; a range of ids lets a search for one VOD look at its rows only,
    /// rather than every match in the library before keeping its own (a
    /// 2.7M-message library: 161 ms for "a" in one VOD, 33 ms with this).
    pub(crate) fn id_range(&self, table: &str, vod_id: Option<i64>) -> Result<(i64, i64)> {
        let Some(vod_id) = vod_id else { return Ok((i64::MIN, i64::MAX)) };
        let sql = format!("SELECT min(id), max(id) FROM {table} WHERE vod_id = ?1");
        let (lo, hi): (Option<i64>, Option<i64>) =
            self.conn.query_row(&sql, [vod_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((lo.unwrap_or(1), hi.unwrap_or(0)))
    }
}

/// Every column of a transcript line, as each INSERT INTO segments names
/// them: the transcriber's, an import's and a kept stretch's copy all go
/// through this list, so a column added later can't be left out of one
/// (a kept stretch lost who was speaking that way).
pub(crate) const SEGMENT_COLUMNS: &str = "vod_id, start, end, text, words, speaker";

/// Every column of a chat message, as each INSERT INTO chat names them (see
/// `SEGMENT_COLUMNS`; a kept stretch's chat lost its subs, gifts and tips).
pub(crate) const CHAT_COLUMNS: &str = "vod_id, time, author, color, text, parts, kind, amount, event_time";

/// Inserts `messages` as VOD `vod_id`'s, on `conn` (in a transaction the caller holds).
pub(crate) fn insert_chat(conn: &Connection, vod_id: i64, messages: &[ChatMessage]) -> Result<()> {
    let mut stmt =
        conn.prepare(&format!("INSERT INTO chat ({CHAT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"))?;
    for m in messages {
        let parts = serde_json::to_string(&m.parts)?;
        stmt.execute(params![
            vod_id,
            m.time,
            m.author,
            m.color,
            m.text(),
            parts,
            m.kind.as_str(),
            m.amount,
            m.event_time
        ])?;
    }
    Ok(())
}

/// A VOD's chat in the library, as `chat::fetch` saves it. Holds the library's
/// lock only while it reads or writes, not while the fetch waits on the network.
/// Another chat become the VOD's meanwhile (an import's) ends the fetch, which
/// writes nothing more, whether or not it has been told to stop yet; so does
/// the VOD deleted. So does its stop (`stopped`), set as the VOD is removed:
/// added back since, the VOD awaits a chat again, but another fetch's.
pub struct LibraryChat<'a> {
    pub db: &'a std::sync::Mutex<Db>,
    pub vod_id: i64,
    /// The fetch's stop (`chat::fetch`'s `cancel`): once it's set, nothing
    /// more is written, neither messages nor how far the slices got, which
    /// are only ever saved together. A quit doesn't set it: it stops the
    /// library's writes, and the next start carries on from the last save.
    pub stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Told after each batch is saved.
    pub on_save: Box<dyn FnMut() + 'a>,
    /// The VOD's start by each message saved (`ChatMessage::start`), for
    /// `chat::vod_start` once the fetch is done. Only this fetch's: one that
    /// carries on from an earlier one goes by the messages it fetched itself.
    pub starts: Vec<f64>,
}

impl LibraryChat<'_> {
    /// The library, to write to: `Canceled` once the VOD's chat isn't this
    /// fetch's to write (`stopped`, `Db::awaits_chat`), looked at under the
    /// lock the write is made under, so nothing comes between.
    fn writing(&self) -> Result<std::sync::MutexGuard<'_, Db>> {
        let db = self.db.lock().unwrap();
        if self.stopped.load(std::sync::atomic::Ordering::Relaxed) || !db.awaits_chat(self.vod_id)? {
            return Err(crate::Canceled.into());
        }
        Ok(db)
    }
}

impl crate::chat::ChatStore for LibraryChat<'_> {
    fn resume(&mut self) -> Result<Option<Vec<f64>>> {
        self.db.lock().unwrap().chat_slices(self.vod_id)
    }

    fn clear(&mut self) -> Result<()> {
        // The old messages' words go out of the index too (some may be gone
        // from the platform since, removed by moderators). Not for a VOD with
        // no old chat, as each one added is: that rewrites every VOD's.
        if self.writing()?.note_old_chat(self.vod_id)? {
            // A part at a time, letting go of the library between them, so a
            // busy chat fetched again doesn't hold everything else up.
            in_parts(|_| Ok(self.writing()?.clear_some_chat(self.vod_id, 1000)? > 0))?;
            in_parts(|begun| self.writing()?.tidy_part("chat_fts", begun))?;
        }
        self.starts.clear();
        self.writing()?.clear_chat(self.vod_id)
    }

    fn drop_range(&mut self, from: f64, to: f64) -> Result<()> {
        self.writing()?.drop_chat_range(self.vod_id, from, to)
    }

    fn save(&mut self, messages: &[ChatMessage], positions: &[f64]) -> Result<()> {
        self.writing()?.add_chat(self.vod_id, messages, positions)?;
        self.starts.extend(messages.iter().filter_map(ChatMessage::start));
        (self.on_save)();
        Ok(())
    }

    fn of_kind(&mut self, kind: Kind) -> Result<Vec<(i64, ChatMessage)>> {
        self.db.lock().unwrap().chat_of_kind(self.vod_id, kind)
    }

    fn demote(&mut self, ids: &[i64]) -> Result<()> {
        self.writing()?.demote_chat(ids)
    }
}

#[cfg(test)]
mod tests;
