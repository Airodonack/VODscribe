//! Search over the library: the query (`query.rs`) run, alternative by
//! alternative, against what was said and what chat wrote.
//!
//! What was said is one stream of timed words per VOD; its lines are only
//! how it's shown. A match is one occurrence of every piece, each phrase
//! contiguous in the stream (across any number of lines), all within the
//! window: the last matched word's end minus the first's start at most
//! `within:`. To find candidates, the rarest word of the pieces (by the
//! index's own counts) is looked up alone: any match holds it, so the lines
//! around each line it's in are read, and matched here. A phrase of common
//! words alone is looked up whole instead, by the lines it can end in
//! (`phrase_ends`). A chat message is a unit of its own: all the pieces in
//! one message, no window.
//!
//! Unquoted words are a phrase first, as above, and those matches can be
//! asked for alone, as they come much sooner (`Db::search_exact`). Then, if
//! they leave room, the words are looked for apart, each a piece of its own,
//! in the words no match has, nor one a minus left out (`Stream::apart`):
//! near each other in the order typed with others between, else in any order,
//! else further apart (`Fit`). The better fits come first.
//!
//! The website's demo searches its fixtures the same way in TypeScript
//! (apps/site/src/lib/tauri/search.ts `searchLibrary`), and its
//! search.test.mjs runs these tests against it: a change to what matches is
//! made there too.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use anyhow::Result;
use rusqlite::{OptionalExtension, ToSql, params};
use serde::Serialize;

use crate::db::{Db, Fit, SearchFilter, SearchHit, SearchResults, Source, TextPart};
use crate::query::{Conjunction, DEFAULT_WITHIN, MOST_WITHIN, Piece, QueryInfo, TOO_WIDE};
use crate::transcript::{Word, find_phrase, has_terms, retimed, says, terms};

/// Bounds for a time filter that isn't set (finite, so SQLite compares them).
const EARLIEST: f64 = f64::MIN;
const LATEST: f64 = f64::MAX;

/// How many names `from:` suggests at most.
const MOST_SUGGESTIONS: usize = 8;

/// How many occurrences `Stream::tightest` tries at most for one first word,
/// where pieces could share words: past it, the tightest set found so far.
const MOST_TRIES: usize = 10_000;

/// How many matches with their words apart are ranked at most: the library's
/// first, where there are more. Words common to every VOD are near each other
/// everywhere, and a search only shows some hundreds.
const MOST_APART: usize = 2_000;

/// More words in a row than this that aren't the match's, inside a match over
/// several lines, are shown as their first and last `ENDS_SHOWN`: a wide
/// window's match can run over half an hour.
const MOST_BETWEEN: usize = 40;
const ENDS_SHOWN: usize = 12;

/// Times are seconds as floats: a hair over the window is in it.
const HAIR: f64 = 1e-9;

/// A phrase whose rarest word is in more lines than this is looked up whole
/// (`common_phrase`): reading around that word would read most of the library.
/// In fewer, reading around each takes a few milliseconds, less than going
/// through a far more common word that ends the phrase.
const COMMON: i64 = 1000;

/// The most words of a phrase looked up whole: each is another phrase to look
/// up, and one this long hardly ever has only common words.
const MOST_ENDS: usize = 10;

/// A name `from:` can take, as the box suggests it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AuthorSuggestion {
    pub name: String,
    /// A VOD's channel: their speech and their own chat.
    pub streamer: bool,
    /// Chat messages under the name.
    pub messages: i64,
}

/// A line the index gives a search to look in.
#[derive(Clone, Copy)]
struct SpokenAt {
    id: i64,
    vod_id: i64,
    start: f64,
    end: f64,
}

impl SpokenAt {
    /// From a row that has these four first, in this order.
    fn read(r: &rusqlite::Row) -> rusqlite::Result<SpokenAt> {
        Ok(SpokenAt { id: r.get(0)?, vod_id: r.get(1)?, start: r.get(2)?, end: r.get(3)? })
    }
}

/// A hit before it's shown: the lines it covers and which of their words
/// are marked.
struct Found {
    position: i64,
    vod_id: i64,
    source: Source,
    time: f64,
    end: f64,
    /// (line or message id, its words), first to last.
    lines: Vec<(i64, Rc<Vec<Word>>)>,
    /// (index into `lines`, word index).
    marked: HashSet<(usize, usize)>,
    fit: Fit,
    author: Option<String>,
    color: Option<String>,
}

impl Found {
    /// Hits that show the same lines are one, with every match in them
    /// marked: a line saying the phrase twice is one hit, as it always was.
    fn key(&self) -> (Source, i64, i64, i64) {
        (self.source, self.vod_id, self.lines[0].0, self.lines[self.lines.len() - 1].0)
    }

    /// Made one with `other`, which shows the same lines: the better fit's
    /// words are the ones marked, both's if they fit alike.
    fn join(&mut self, other: Found) {
        match other.fit.cmp(&self.fit) {
            Ordering::Less => *self = other,
            Ordering::Equal => {
                self.time = self.time.min(other.time);
                self.end = self.end.max(other.end);
                self.marked.extend(other.marked);
            }
            Ordering::Greater => {}
        }
    }

    fn into_hit(self) -> SearchHit {
        let mut words: Vec<&Word> = Vec::new();
        let mut marked = Vec::new();
        for (l, (_, line)) in self.lines.iter().enumerate() {
            for (w, word) in line.iter().enumerate() {
                if self.marked.contains(&(l, w)) {
                    marked.push(words.len());
                }
                words.push(word);
            }
        }
        let (words, marked) = if self.lines.len() > 1 {
            shortened(&words, &marked)
        } else {
            (words.into_iter().cloned().collect(), marked)
        };
        let ranges: Vec<(usize, usize)> = marked.into_iter().map(|w| (w, w)).collect();
        SearchHit {
            vod_id: self.vod_id,
            source: self.source,
            id: self.lines[0].0,
            time: self.time,
            end: self.end,
            lines: self.lines.len(),
            parts: highlight(&words, &ranges),
            fit: self.fit,
            author: self.author,
            color: self.color,
        }
    }
}

/// What one alternative finds.
#[derive(Default)]
struct Ran {
    found: Vec<Found>,
    /// The words of the matches as typed that a minus left out: a looser
    /// match with one of them would bring that moment back.
    left_out: Taken,
    /// It stopped once there was more than asked for.
    stopped: bool,
}

impl Ran {
    fn new(found: Vec<Found>, left_out: Taken, limit: usize) -> Ran {
        Ran { stopped: found.len() > limit, found, left_out }
    }
}

impl Db {
    /// Searches the library for `query` in the language of `query.rs`. The
    /// filter's VOD, sources, window and who are defaults the typed text
    /// overrides (`in:`, `within:`, `from:`).
    /// Hits are ordered by how they fit (`Fit`), then by VOD, in library
    /// order, then by time within the VOD; at most `limit`, and `truncated` if
    /// there were more.
    pub fn search(&self, query: &str, filter: &SearchFilter, limit: usize) -> Result<SearchResults> {
        self.run_search(query, filter, limit, false)
    }

    /// `search`'s matches as typed alone, which come first in it: to show
    /// while it looks for the words apart, if there's `more` to look for.
    pub fn search_exact(&self, query: &str, filter: &SearchFilter, limit: usize) -> Result<SearchResults> {
        self.run_search(query, filter, limit, true)
    }

    fn run_search(&self, query: &str, filter: &SearchFilter, limit: usize, exact: bool) -> Result<SearchResults> {
        let none = |info: QueryInfo| SearchResults {
            hits: Vec::new(),
            truncated: false,
            more: false,
            stopped: false,
            query: info,
        };
        // The filter's window as typed ones are (`query::parse`): the page keeps it in bounds.
        if filter.within.is_some_and(|w| w > MOST_WITHIN) {
            return Ok(none(QueryInfo::error(TOO_WIDE.into())));
        }
        let parsed = match crate::query::parse(query) {
            Ok(q) => q,
            Err(e) => return Ok(none(QueryInfo::error(e))),
        };
        let mut info = QueryInfo::of(&parsed);
        let mut conjunctions = match parsed.conjunctions() {
            Ok(c) => c,
            Err(e) => return Ok(none(QueryInfo { error: Some(e), ..info })),
        };
        // What was typed can't be looked for: not all that the filters pass, as if it weren't there.
        if parsed.wordless && conjunctions.iter().all(|c| c.pieces.is_empty()) {
            let error = Some("Search can't find punctuation or most emoji: add a word, or take them out.".into());
            return Ok(none(QueryInfo { error, ..info }));
        }
        let within = parsed.within.or(filter.within).unwrap_or(DEFAULT_WITHIN);
        // The filter's names, as `from:` takes them: "a, b" is either.
        let from = crate::query::names(filter.from.as_deref().unwrap_or(""));
        // Nothing typed but a name in the filter: what `from:` typed alone lists.
        if parsed.tree.is_none() && !from.is_empty() {
            conjunctions.push(Conjunction::default());
        }
        // The filter's who, for an alternative that doesn't name its own.
        let add_who = |c: &mut Conjunction| {
            if c.from.is_empty() {
                c.from.extend(from.iter().cloned());
            }
        };
        conjunctions.iter_mut().for_each(add_who);
        // Exclusions alone have nothing to leave things out of.
        let looks = |c: &Conjunction| !c.pieces.is_empty() || c.filtered();
        if !conjunctions.iter().any(looks) && conjunctions.iter().any(|c| !c.not.is_empty()) {
            info.error = Some("Add a word or a filter: a minus only leaves things out.".into());
        }
        // No text fits in a window of no time.
        if within <= 0.0 {
            return Ok(none(info));
        }
        // `c`'s matches in the sources asked for; with `taken`, its words apart.
        let run = |c: &Conjunction, limit: usize, taken: Option<&Taken>| -> Result<Ran> {
            let (speech, chat) = match c.sources {
                Some(s) => (s.audio, s.chat),
                None => (filter.speech, filter.chat),
            };
            let mut ran =
                if speech { self.search_speech(c, filter.vod_id, within, limit, taken)? } else { Ran::default() };
            if chat {
                let written = self.search_chat(c, filter.vod_id, limit, taken.is_some())?;
                ran.stopped |= written.len() > limit;
                ran.found.extend(written);
            }
            Ok(ran)
        };
        let mut found: Vec<Found> = Vec::new();
        let mut left_out: Vec<Taken> = Vec::new();
        for c in &conjunctions {
            let ran = if looks(c) { run(c, limit, None)? } else { Ran::default() };
            found.extend(ran.found);
            left_out.push(ran.left_out);
        }
        found = merge(found);
        // The words apart, if there's room under the exact matches: each
        // alternative with unquoted words side by side, and what a minus left
        // out of it. (As many alternatives as above, so not too many here either.)
        let mut apart: Vec<(Conjunction, Taken)> = Vec::new();
        if found.len() <= limit {
            let all = conjunctions.iter().zip(parsed.words_apart().unwrap_or_default()).zip(left_out);
            for ((typed, mut c), left_out) in all {
                if c.pieces.len() > typed.pieces.len() {
                    add_who(&mut c);
                    apart.push((c, left_out));
                }
            }
        }
        let more = exact && !apart.is_empty();
        let mut stopped = false;
        if !exact && !apart.is_empty() {
            let words = words_of(&found);
            for (c, mut taken) in apart {
                taken.extend(&words);
                let ran = run(&c, limit.max(MOST_APART), Some(&taken))?;
                found.extend(ran.found);
                stopped |= ran.stopped;
            }
            found = merge(found);
        }
        // The best fit, then library position, newest VOD first, then time.
        found.sort_by(|a, b| {
            (a.fit, a.position).cmp(&(b.fit, b.position)).then(b.vod_id.cmp(&a.vod_id)).then(a.time.total_cmp(&b.time))
        });
        let truncated = found.len() > limit;
        let hits = found.into_iter().take(limit).map(Found::into_hit).collect();
        Ok(SearchResults { hits, truncated, more, stopped, query: info })
    }

    /// Names `from:` could mean, starting with `prefix` in any case: the
    /// channels of the library's VODs first, then chatters with the most
    /// messages there (in VOD `vod_id`, if given). At most `MOST_SUGGESTIONS`.
    pub fn author_suggestions(&self, prefix: &str, vod_id: Option<i64>) -> Result<Vec<AuthorSuggestion>> {
        let prefix = prefix.trim();
        // Every name from `prefix` on that still starts with it, as NOCASE
        // compares (ASCII folded, then bytes): the highest character ends it.
        let upto = format!("{prefix}\u{10FFFF}");
        let mut out: Vec<AuthorSuggestion> = Vec::new();
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT channel FROM vods JOIN vod_order o ON o.vod_id = vods.id
             WHERE channel COLLATE NOCASE >= ?1 AND channel COLLATE NOCASE < ?2 AND (?3 IS NULL OR vods.id = ?3)
             ORDER BY channel COLLATE NOCASE LIMIT ?4",
        )?;
        for name in stmt.query_map(params![prefix, upto, vod_id, MOST_SUGGESTIONS as i64], |r| r.get::<_, String>(0))? {
            let name = name?;
            if !out.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
                out.push(AuthorSuggestion { name, streamer: true, messages: 0 });
            }
        }
        let mut stmt = self.conn.prepare(
            "SELECT author, count(*) AS n FROM chat
             WHERE author COLLATE NOCASE >= ?1 AND author COLLATE NOCASE < ?2 AND (?3 IS NULL OR vod_id = ?3)
                 AND vod_id IN (SELECT vod_id FROM vod_order)
             GROUP BY author COLLATE NOCASE ORDER BY n DESC, author COLLATE NOCASE LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![prefix, upto, vod_id, MOST_SUGGESTIONS as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (name, messages) = row?;
            match out.iter().position(|s| s.name.eq_ignore_ascii_case(&name)) {
                Some(i) => out[i].messages = messages,
                None if out.len() < MOST_SUGGESTIONS => out.push(AuthorSuggestion { name, streamer: false, messages }),
                None => {}
            }
        }
        Ok(out)
    }

    /// The library's VODs, in its order, with their positions: the
    /// filter's one or all, and if `channels` names any, only theirs.
    fn library_vods(&self, vod_id: Option<i64>, channels: &[String]) -> Result<Vec<(i64, i64)>> {
        let mut sql = "SELECT o.vod_id, o.position FROM vod_order o JOIN vods ON vods.id = o.vod_id
                       WHERE (?1 IS NULL OR o.vod_id = ?1)"
            .to_string();
        let mut args: Vec<&dyn ToSql> = vec![&vod_id];
        if !channels.is_empty() {
            sql += &format!(" AND vods.channel COLLATE NOCASE IN ({})", numbered(2, channels.len()));
            args.extend(channels.iter().map(|n| n as &dyn ToSql));
        }
        sql += " ORDER BY o.position, o.vod_id DESC";
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(&args[..], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What was said that matches `c`. With `from:`, only the VODs of the
    /// channels named: all their speech is the streamer's (there's no telling
    /// voices apart yet). With `taken`, `c` has its words apart, and none of
    /// those is in a match (`Stream::apart`).
    fn search_speech(
        &self,
        c: &Conjunction,
        vod_id: Option<i64>,
        within: f64,
        limit: usize,
        taken: Option<&Taken>,
    ) -> Result<Ran> {
        let vods = self.library_vods(vod_id, &c.from)?;
        if vods.is_empty() {
            return Ok(Ran::default());
        }
        if c.pieces.is_empty() {
            return Ok(Ran::new(self.list_speech(c, &vods, within, limit)?, Taken::new(), limit));
        }
        let Some(anchor) = self.anchor(&c.pieces)? else { return Ok(Ran::default()) };
        let positions: HashMap<i64, i64> = vods.iter().copied().collect();
        let (lo, hi) = self.id_range("segments", vod_id)?;
        let phrase = common_phrase(&c.pieces, &anchor);
        // An import's lines needn't have the same words in their text, which
        // the index has, as in their words, which are matched: there only the
        // anchor finds what it always did.
        let imported = if phrase.is_some() { self.imported(&vods)? } else { HashSet::new() };
        // The lines `fts` finds, in the library's order, then by time.
        let sql = |columns: &str, whose: &str| {
            format!(
                "SELECT s.id, s.vod_id, s.start, s.end{columns} FROM segments_fts f
                 JOIN segments s ON s.id = f.rowid
                 JOIN vod_order v ON v.vod_id = s.vod_id
                 WHERE segments_fts MATCH ?1 AND f.rowid BETWEEN ?2 AND ?3 AND (?4 IS NULL OR s.vod_id = ?4){whose}
                 ORDER BY v.position, v.vod_id DESC, s.start, s.id"
            )
        };
        let mut whole;
        let by_phrase: Box<dyn Iterator<Item = Result<SpokenAt>> + '_> = match phrase {
            Some(p) if imported.len() < vods.len() => {
                whole =
                    self.conn.prepare(&sql(", s.text", " AND s.vod_id NOT IN (SELECT vod_id FROM vod_annotations)"))?;
                let rows = whole.query_map(params![phrase_ends(p), lo, hi, vod_id], |r| {
                    Ok((SpokenAt::read(r)?, r.get::<_, String>(4)?))
                })?;
                let positions = &positions;
                // The last line given: the next occurrence can share lines with
                // the one before, but doesn't begin before it, so only the
                // lines past this one are new.
                let mut last: Option<SpokenAt> = None;
                Box::new(rows.flat_map(move |row| {
                    let lines = row.map_err(anyhow::Error::from).and_then(|(line, text)| {
                        if positions.contains_key(&line.vod_id) {
                            self.ending_in(p, line, &text)
                        } else {
                            Ok(Vec::new())
                        }
                    });
                    match lines {
                        Ok(mut lines) => {
                            lines.retain(|l| {
                                last.is_none_or(|s| s.vod_id != l.vod_id || (s.start, s.id) < (l.start, l.id))
                            });
                            last = lines.last().copied().or(last);
                            lines.into_iter().map(Ok).collect::<Vec<_>>()
                        }
                        Err(e) => vec![Err(e)],
                    }
                }))
            }
            _ => Box::new(std::iter::empty()),
        };
        let mut around;
        let by_anchor: Box<dyn Iterator<Item = Result<SpokenAt>> + '_> = if phrase.is_none() || !imported.is_empty() {
            let whose = if phrase.is_some() { " AND +s.vod_id IN (SELECT vod_id FROM vod_annotations)" } else { "" };
            // (The + keeps SQLite from going by VOD, a look in the text index for each line.)
            around = self.conn.prepare(&sql("", whose))?;
            // Terms are alphanumeric only, so quoting one can't inject FTS syntax.
            let fts = format!("\"{}\"{}", anchor.term, if anchor.prefix { "*" } else { "" });
            Box::new(
                around.query_map(params![fts, lo, hi, vod_id], SpokenAt::read)?.map(|r| r.map_err(anyhow::Error::from)),
            )
        } else {
            Box::new(std::iter::empty())
        };
        // Each VOD's lines come from one of the two: taken in the library's order.
        let order: HashMap<i64, usize> = vods.iter().enumerate().map(|(i, &(vod, _))| (vod, i)).collect();
        let rows = in_order(by_phrase, by_anchor, &order);
        // The lines the phrase was found in have all its words.
        let lines_with = if phrase.is_some() && imported.is_empty() {
            LinesWith::new()
        } else {
            self.lines_with(&c.pieces, &anchor, (lo, hi))?
        };
        let (after, before) = (c.after.unwrap_or(EARLIEST), c.before.unwrap_or(LATEST));
        let mut out: Vec<Found> = Vec::new();
        let mut left_out = Taken::new();
        // The VOD under way: its lines read so far, matches not yet kept (and
        // how many of them a minus doesn't leave out), and the words of those
        // kept (a match sharing one isn't reported again).
        let mut stream: Option<Stream> = None;
        let mut pending: Vec<Candidate> = Vec::new();
        let mut waiting = 0;
        let mut kept = Kept::default();
        // Once there are more than enough, the anchors still able to change
        // which come first are read (those up to a window past), then no more.
        let mut stop_after: Option<f64> = None;
        for row in rows {
            let SpokenAt { id: line_id, vod_id: vod, start, end } = row?;
            let Some(&position) = positions.get(&vod) else { continue };
            let new_vod = stream.as_ref().is_none_or(|s| s.vod_id != vod);
            if new_vod || stop_after.is_some_and(|t| start > t) {
                keep(&mut pending, &mut kept, &mut out);
                waiting = 0;
                if out.len() > limit {
                    break;
                }
                stop_after = None;
            }
            if new_vod {
                stream = Some(Stream::new(vod, position));
                kept = Kept::default();
            }
            let stream = stream.as_mut().expect("set above");
            let (lo, hi) = (start - within, end + within);
            stream.cover(self, lo, hi)?;
            let Some(at) = stream.line_at(start, line_id) else { continue };
            let Some(scope) = stream.may_match(at, lo, hi, c, &anchor, &lines_with) else { continue };
            stream.read_lines(self, scope.clone())?;
            // A match's exclusions are looked for around it, in the window's lines.
            if !c.not.is_empty() {
                stream.read(self, lo, hi)?;
            }
            for candidate in stream.matches(at, &anchor, c, within, scope, taken) {
                if candidate.left_out && taken.is_none() {
                    left_out.extend(candidate.words);
                } else if candidate.start >= after && candidate.start < before {
                    waiting += usize::from(!candidate.left_out);
                    pending.push(candidate);
                }
            }
            if stop_after.is_none() && out.len() + waiting > limit {
                stop_after = Some(end + within);
            }
        }
        keep(&mut pending, &mut kept, &mut out);
        Ok(Ran::new(out, left_out, limit))
    }

    /// Which of `vods` have an imported transcript.
    fn imported(&self, vods: &[(i64, i64)]) -> Result<HashSet<i64>> {
        let mut stmt = self.conn.prepare("SELECT vod_id FROM vod_annotations")?;
        let all = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<HashSet<i64>>>()?;
        Ok(vods.iter().map(|&(vod, _)| vod).filter(|vod| all.contains(vod)).collect())
    }

    /// The lines of the occurrences of phrase `p` that end in `line`, whose
    /// text is `text`, first to last: it and those before it they begin in.
    /// None if none ends there: `phrase_ends` finds each line one could.
    fn ending_in(&self, p: &Piece, line: SpokenAt, text: &str) -> Result<Vec<SpokenAt>> {
        let said = folded(text);
        let whole = (0..said.len()).any(|i| begins(&said[i..], &p.terms, p.prefix));
        // How many of the phrase's words come before the line, each way it can begin with the rest.
        let mut left: Vec<usize> = (1..p.terms.len()).filter(|&n| begins(&said, &p.terms[n..], p.prefix)).collect();
        // The lines before it, the nearest first; how many of them an
        // occurrence is in, and how many words they have.
        let mut before: Vec<SpokenAt> = Vec::new();
        let (mut reach, mut words) = (0, 0);
        if !left.is_empty() {
            let mut stmt = self.conn.prepare_cached(
                "SELECT id, vod_id, start, end, text FROM segments
                 WHERE vod_id = ?1 AND (start, id) < (?2, ?3) ORDER BY start DESC, id DESC",
            )?;
            let mut rows = stmt.query(params![line.vod_id, line.start, line.id])?;
            while !left.is_empty() {
                let Some(r) = rows.next()? else { break };
                let said = folded(&r.get::<_, String>(4)?);
                before.push(SpokenAt::read(r)?);
                // Those whose words before what's read so far end this line.
                left.retain(|&n| {
                    let rest = &p.terms[..n - words];
                    let shared = rest.len().min(said.len());
                    rest[rest.len() - shared..] == said[said.len() - shared..]
                });
                words += said.len();
                if left.iter().any(|&n| n <= words) {
                    reach = before.len();
                }
                left.retain(|&n| n > words);
            }
        }
        if reach == 0 && !whole {
            return Ok(Vec::new());
        }
        before.truncate(reach);
        before.reverse();
        before.push(line);
        Ok(before)
    }

    /// Speech with no pieces to find (`from:x`, `after:1h -word`): each line
    /// passing the filters is a hit.
    fn list_speech(&self, c: &Conjunction, vods: &[(i64, i64)], within: f64, limit: usize) -> Result<Vec<Found>> {
        let (after, before) = (c.after.unwrap_or(EARLIEST), c.before.unwrap_or(LATEST));
        let mut stmt = self.conn.prepare(
            "SELECT id, start, end, text, words FROM segments WHERE vod_id = ?1 AND start >= ?2 AND start < ?3
             ORDER BY start, id",
        )?;
        let mut out = Vec::new();
        for &(vod_id, position) in vods {
            let mut stream = Stream::new(vod_id, position);
            let rows = stmt.query_map(params![vod_id, after, before], |r| {
                Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
            })?;
            for row in rows {
                let (id, start, end, text, words): (i64, f64, f64, String, String) = row?;
                let ((time, end), words) = if c.not.is_empty() {
                    let mut line = Line::new(id, start, end, text, Some(words));
                    line.read(self)?;
                    (line.span(), line.words)
                } else {
                    // The stream has the line among its window's: read there,
                    // rather than here as well.
                    stream.cover(self, start - within, end + within)?;
                    stream.read(self, start - within, end + within)?;
                    let Some(at) = stream.line_at(start, id) else { continue };
                    stream.read_lines(self, at..at + 1)?;
                    let line = &stream.lines[at];
                    let (first, last) = line.span();
                    if stream.excluded(&c.not, first, last, within) {
                        continue;
                    }
                    ((first, last), line.words.clone())
                };
                out.push(Found {
                    position,
                    vod_id,
                    source: Source::Speech,
                    time,
                    end,
                    lines: vec![(id, words)],
                    marked: HashSet::new(),
                    fit: Fit::Exact,
                    author: None,
                    color: None,
                });
                if out.len() > limit {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    /// The word to look up first: the pieces' rarest whole word, by how many
    /// lines the index has it in. The word being typed is only a prefix, too
    /// common to start from, unless it's the only word. None if a whole word
    /// is in no line at all: nothing can match.
    fn anchor(&self, pieces: &[Piece]) -> Result<Option<Anchor>> {
        let words: Vec<&String> = pieces.iter().flat_map(whole).collect();
        if words.is_empty() {
            let typed = pieces.iter().find_map(|p| p.terms.last()).expect("pieces have terms");
            return Ok(Some(Anchor { term: typed.clone(), prefix: true, lines: 0 }));
        }
        let mut stmt = self.conn.prepare("SELECT doc FROM segments_vocab WHERE term = ?1")?;
        let mut best: Option<(i64, &String)> = None;
        for term in words {
            let lines: i64 = stmt.query_row([term], |r| r.get(0)).optional()?.unwrap_or(0);
            if lines == 0 {
                return Ok(None);
            }
            if best.is_none_or(|(n, _)| lines < n) {
                best = Some((lines, term));
            }
        }
        Ok(best.map(|(lines, term)| Anchor { term: term.clone(), prefix: false, lines }))
    }

    /// The lines each word of the pieces is in (the one being typed: any
    /// word it begins), but the anchor's, in the lines with ids `range`;
    /// for `Stream::may_match`.
    fn lines_with(&self, pieces: &[Piece], anchor: &Anchor, range: (i64, i64)) -> Result<LinesWith> {
        let mut out = LinesWith::new();
        #[cfg(test)]
        if tests::NO_SHORTCUT.get() {
            return Ok(out);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT rowid FROM segments_fts WHERE segments_fts MATCH ?1 AND rowid BETWEEN ?2 AND ?3")?;
        let own = anchor.key();
        for p in pieces {
            for i in 0..p.terms.len() {
                let key = key(p, i);
                if key == own || out.contains_key(&key) {
                    continue;
                }
                // Alphanumeric, as `fts_phrase`.
                let fts = format!("\"{}\"{}", p.terms[i], if key.ends_with('*') { "*" } else { "" });
                let ids = stmt.query_map(params![fts, range.0, range.1], |r| r.get(0))?;
                out.insert(key, ids.collect::<rusqlite::Result<_>>()?);
            }
        }
        Ok(out)
    }

    /// What chat wrote that matches `c`: every piece in one message, none
    /// of the exclusions; `from:` by the message's author, in any case. With
    /// `apart`, `c` has its words apart (`Message::found`).
    fn search_chat(&self, c: &Conjunction, vod_id: Option<i64>, limit: usize, apart: bool) -> Result<Vec<Found>> {
        if c.pieces.is_empty() && c.from.is_empty() {
            return self.list_chat(c, vod_id, limit);
        }
        let (after, before) = (c.after.unwrap_or(EARLIEST), c.before.unwrap_or(LATEST));
        // All the pieces in the message, as far as the index can tell.
        let fts = c.pieces.iter().map(fts_phrase).collect::<Vec<_>>().join(" AND ");
        let (lo, hi) = if c.pieces.is_empty() { (0, 0) } else { self.id_range("chat", vod_id)? };
        let mut args: Vec<&dyn ToSql> = vec![&vod_id, &after, &before];
        let mut sql = if c.pieces.is_empty() {
            // By the author index.
            "SELECT c.id, c.vod_id, c.time, c.text, c.author, c.color, v.position FROM chat c
             JOIN vod_order v ON v.vod_id = c.vod_id WHERE 1"
                .to_string()
        } else {
            args.extend([&fts as &dyn ToSql, &lo, &hi]);
            "SELECT c.id, c.vod_id, c.time, c.text, c.author, c.color, v.position FROM chat_fts f
             JOIN chat c ON c.id = f.rowid JOIN vod_order v ON v.vod_id = c.vod_id
             WHERE chat_fts MATCH ?4 AND f.rowid BETWEEN ?5 AND ?6"
                .to_string()
        };
        sql += " AND (?1 IS NULL OR c.vod_id = ?1) AND c.time >= ?2 AND c.time < ?3";
        if !c.from.is_empty() {
            sql += &format!(" AND c.author COLLATE NOCASE IN ({})", numbered(args.len() + 1, c.from.len()));
            args.extend(c.from.iter().map(|n| n as &dyn ToSql));
        }
        sql += " ORDER BY v.position, v.vod_id DESC, c.time, c.id";
        // Exclusions are checked here, and that words apart are each a word of
        // its own, so only without them does SQLite know how many rows are enough.
        if c.not.is_empty() && !apart {
            sql += &format!(" LIMIT {}", limit + 1);
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(&args[..])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let message = Message::read(r, r.get(1)?, r.get(6)?)?;
            out.extend(message.found(c, apart));
            if out.len() > limit {
                break;
            }
        }
        Ok(out)
    }

    /// Chat with no pieces and no author (`in:chat`, `after:1h -gg`): every
    /// message passing the filters, VOD by VOD so that only as many are read
    /// as are shown.
    fn list_chat(&self, c: &Conjunction, vod_id: Option<i64>, limit: usize) -> Result<Vec<Found>> {
        let (after, before) = (c.after.unwrap_or(EARLIEST), c.before.unwrap_or(LATEST));
        let mut stmt = self.conn.prepare(
            "SELECT id, vod_id, time, text, author, color FROM chat WHERE vod_id = ?1 AND time >= ?2 AND time < ?3
             ORDER BY time, id",
        )?;
        let mut out = Vec::new();
        for (vod, position) in self.library_vods(vod_id, &[])? {
            let mut rows = stmt.query(params![vod, after, before])?;
            while let Some(r) = rows.next()? {
                out.extend(Message::read(r, vod, position)?.found(c, false));
                if out.len() > limit {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }
}

/// A chat message as a search reads it: id, VOD, time, text, author and
/// color first, in that order.
struct Message {
    id: i64,
    vod_id: i64,
    position: i64,
    time: f64,
    text: String,
    author: String,
    color: Option<String>,
}

impl Message {
    fn read(r: &rusqlite::Row, vod_id: i64, position: i64) -> rusqlite::Result<Message> {
        Ok(Message {
            id: r.get(0)?,
            vod_id,
            position,
            time: r.get(2)?,
            text: r.get(3)?,
            author: r.get(4)?,
            color: r.get(5)?,
        })
    }

    /// The hit, if it has every piece of `c` and none of its exclusions. With
    /// `apart`, `c` has its words apart, and each is a word of its own.
    fn found(self, c: &Conjunction, apart: bool) -> Option<Found> {
        // Chat has no word timings; every word is at the message's time.
        let time = self.time;
        let words: Vec<Word> =
            self.text.split_whitespace().map(|w| Word { text: w.to_string(), start: time, end: time }).collect();
        let found: Vec<Vec<(usize, usize)>> =
            c.pieces.iter().map(|p| find_phrase(&words, &p.terms, p.prefix)).collect();
        if found.iter().any(Vec::is_empty) || c.not.iter().any(|p| !find_phrase(&words, &p.terms, false).is_empty()) {
            return None;
        }
        let fit = if apart { apart_in(&found, &c.pieces)? } else { Fit::Exact };
        let marked = found.iter().flatten().flat_map(|&(a, b)| (a..=b).map(|w| (0, w))).collect();
        Some(Found {
            position: self.position,
            vod_id: self.vod_id,
            source: Source::Chat,
            time,
            end: time,
            lines: vec![(self.id, Rc::new(words))],
            marked,
            fit,
            author: Some(self.author),
            color: self.color,
        })
    }
}

/// How a message has pieces that are words apart, each with words of its own
/// there (`found`, each piece's as `find_phrase` gives them); None if it hasn't.
fn apart_in(found: &[Vec<(usize, usize)>], pieces: &[Piece]) -> Option<Fit> {
    let turns: Vec<bool> = pieces.iter().map(|p| p.follows).collect();
    if each_has_one(found, &turns) {
        return Some(Fit::InOrder);
    }
    each_has_one(found, &vec![false; pieces.len()]).then_some(Fit::AnyOrder)
}

/// Whether each piece can have words of its own in a message ("go go" is two
/// of them), those `turns` says after the piece's before them.
fn each_has_one(found: &[Vec<(usize, usize)>], turns: &[bool]) -> bool {
    fn fits(
        found: &[Vec<(usize, usize)>],
        turns: &[bool],
        chosen: &mut Vec<(usize, usize)>,
        tries: &mut usize,
    ) -> bool {
        let j = chosen.len();
        if j == found.len() {
            return true;
        }
        let from = if turns[j] { chosen[j - 1].1 + 1 } else { 0 };
        found[j].iter().any(|&(a, b)| {
            if a < from || *tries == 0 {
                return false;
            }
            *tries -= 1;
            if chosen.iter().any(|&(c, d)| a <= d && c <= b) {
                return false;
            }
            chosen.push((a, b));
            let all = fits(found, turns, chosen, tries);
            chosen.pop();
            all
        })
    }
    let mut tries = MOST_TRIES;
    fits(found, turns, &mut Vec::new(), &mut tries)
}

/// `?first, ?first+1, …`: `count` numbered parameters for an IN list.
fn numbered(first: usize, count: usize) -> String {
    (first..first + count).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ")
}

fn fts_phrase(p: &Piece) -> String {
    format!("\"{}\"{}", p.terms.join(" "), if p.prefix { "*" } else { "" })
}

/// The phrase to look up whole: the only piece, of a few words, the rarest
/// of them (the anchor) in many lines.
fn common_phrase<'a>(pieces: &'a [Piece], anchor: &Anchor) -> Option<&'a Piece> {
    #[cfg(test)]
    if tests::NO_SHORTCUT.get() {
        return None;
    }
    #[cfg(not(test))]
    let common = COMMON;
    #[cfg(test)]
    let common = tests::COMMON_FROM.get();
    let [p] = pieces else { return None };
    ((2..=MOST_ENDS).contains(&p.terms.len()) && anchor.lines > common).then_some(p)
}

/// The index's query for the lines phrase `p` can end in: those with all of
/// it, and those beginning with its last words, from any on, the rest of it
/// ending the line before. Far fewer than have its rarest word, where that's
/// a common one.
fn phrase_ends(p: &Piece) -> String {
    let star = if p.prefix { "*" } else { "" };
    let from = |n: usize| format!("{}\"{}\"{star}", if n > 0 { "^" } else { "" }, p.terms[n..].join(" "));
    (0..p.terms.len()).map(from).collect::<Vec<_>>().join(" OR ")
}

/// Whether `said` begins with `terms`, the last of them a prefix if `prefix`.
fn begins(said: &[String], terms: &[String], prefix: bool) -> bool {
    said.len() >= terms.len()
        && terms
            .iter()
            .zip(said)
            .enumerate()
            .all(|(i, (q, t))| if prefix && i == terms.len() - 1 { t.starts_with(q.as_str()) } else { t == q })
}

/// `a` and `b`, each in `order` of their VODs and with no VOD in both, as one.
fn in_order<'a>(
    a: Box<dyn Iterator<Item = Result<SpokenAt>> + 'a>,
    b: Box<dyn Iterator<Item = Result<SpokenAt>> + 'a>,
    order: &'a HashMap<i64, usize>,
) -> impl Iterator<Item = Result<SpokenAt>> + 'a {
    let (mut a, mut b) = (a.peekable(), b.peekable());
    // An error first, to end the search; a VOD that isn't searched is passed over whenever it comes.
    let place = move |next: Option<&Result<SpokenAt>>| match next {
        Some(Ok(line)) => order.get(&line.vod_id).copied().unwrap_or(0),
        Some(Err(_)) => 0,
        None => usize::MAX,
    };
    std::iter::from_fn(move || if place(a.peek()) <= place(b.peek()) { a.next() } else { b.next() })
}

/// The matches kept so far in the VOD under way.
#[derive(Default)]
struct Kept {
    /// Their words, as (line id, word index).
    words: HashSet<(i64, usize)>,
    /// Where in the hits each stretch of lines (first and last line id) is.
    hits: HashMap<(i64, i64), usize>,
}

/// Kept from `pending`: the best fit first, then the tightest (then the
/// earliest), each match none of whose words is in one kept already, or left
/// out for a minus. So where a word repeats near a phrase, the set with the
/// nearer one is the match. A match showing the same lines as one kept is
/// marked in it, so `out` counts hits as they're shown (a line saying the word
/// twice is one).
fn keep(pending: &mut Vec<Candidate>, kept: &mut Kept, out: &mut Vec<Found>) {
    let span = |c: &Candidate| c.found.end - c.found.time;
    pending.sort_by(|a, b| {
        a.found.fit.cmp(&b.found.fit).then(span(a).total_cmp(&span(b))).then(a.found.time.total_cmp(&b.found.time))
    });
    for c in pending.drain(..) {
        if c.words.iter().any(|w| kept.words.contains(w)) {
            continue;
        }
        kept.words.extend(c.words);
        if c.left_out {
            continue;
        }
        let (_, _, first, last) = c.found.key();
        match kept.hits.get(&(first, last)) {
            Some(&i) => out[i].join(c.found),
            None => {
                kept.hits.insert((first, last), out.len());
                out.push(c.found);
            }
        }
    }
}

/// One hit for each stretch of lines in `found`, in the order they came.
fn merge(found: Vec<Found>) -> Vec<Found> {
    let mut merged: Vec<Found> = Vec::new();
    let mut at: HashMap<(Source, i64, i64, i64), usize> = HashMap::new();
    for f in found {
        match at.get(&f.key()) {
            Some(&i) => merged[i].join(f),
            None => {
                at.insert(f.key(), merged.len());
                merged.push(f);
            }
        }
    }
    merged
}

/// Words said, as (line id, word index).
type Taken = HashSet<(i64, usize)>;

/// The words the matches in what was said have.
fn words_of(found: &[Found]) -> Taken {
    let spoken = found.iter().filter(|f| f.source == Source::Speech);
    spoken.flat_map(|f| f.marked.iter().map(move |&(l, w)| (f.lines[l].0, w))).collect()
}

struct Anchor {
    term: String,
    prefix: bool,
    /// How many lines it's in; 0 for a prefix, not counted.
    lines: i64,
}

/// For words of the pieces (`key`), the ids of the lines they're in.
type LinesWith = HashMap<String, HashSet<i64>>;

/// Piece `p`'s word `i` as `LinesWith` knows it: the word, or the word
/// being typed with a `*`, as FTS writes a prefix.
fn key(p: &Piece, i: usize) -> String {
    let typed = p.prefix && i == p.terms.len() - 1;
    format!("{}{}", p.terms[i], if typed { "*" } else { "" })
}

impl Anchor {
    fn key(&self) -> String {
        format!("{}{}", self.term, if self.prefix { "*" } else { "" })
    }
}

/// A piece's whole words: all but the one being typed.
fn whole(p: &Piece) -> &[String] {
    &p.terms[..p.terms.len() - usize::from(p.prefix)]
}

/// An occurrence of a piece (a range of places) and its first word's start
/// and last word's end.
struct Timed {
    start: f64,
    end: f64,
    range: Range<usize>,
}

/// What a match's pieces can be, for the tightest set of them.
struct Pieces<'a> {
    /// Each one's occurrences.
    found: &'a [Vec<Range<usize>>],
    /// Whether it has to come after the one before it.
    turns: &'a [bool],
    /// The first of those it can change places with, or itself: the ones with
    /// the same occurrences ("go go"), where none have to come in turn.
    same: Vec<usize>,
}

/// What a piece can take in a match: its occurrences, the soonest-ending
/// first. `alike`: a piece before it with the same ones, which takes one
/// before its. `in_turn`: it comes after the piece before it.
struct Choices {
    timed: Vec<Timed>,
    alike: Option<usize>,
    in_turn: bool,
}

/// The best match through an anchor word: an occurrence per piece, as ranges
/// of the places around it.
struct Best {
    fit: Fit,
    places: Vec<Place>,
    set: Vec<Range<usize>>,
}

/// The time a match's occurrences must lie in: from its first word's start
/// to the window's end.
#[derive(Clone, Copy)]
struct Window {
    start: f64,
    end: f64,
    /// Lines overlap in it: their words aren't in one order by time and by text.
    mixed: bool,
}

/// A match in what was said, and its words as (line id, word index).
struct Candidate {
    start: f64,
    words: Vec<(i64, usize)>,
    found: Found,
    /// A minus is near it: not shown, nor its words in a looser match.
    left_out: bool,
}

/// A line of a VOD's transcript, its words folded as the index folds them.
/// Its words are read from their JSON only when a window it's in could
/// hold a match (`Stream::may_match`): most lines around a common word's
/// lines never are.
struct Line {
    id: i64,
    start: f64,
    end: f64,
    /// Whether it has any words to match (a line of "…" doesn't).
    has_terms: bool,
    /// Until read: its text, and its words' JSON if it came with it (else
    /// it's fetched when the line is read).
    saved: Option<(String, Option<String>)>,
    words: Rc<Vec<Word>>,
    /// (term, the word it's from).
    terms: Vec<(String, usize)>,
}

impl Line {
    fn new(id: i64, start: f64, end: f64, text: String, words: Option<String>) -> Line {
        let has_terms = has_terms(&text);
        Line { id, start, end, has_terms, saved: Some((text, words)), words: Rc::default(), terms: Vec::new() }
    }

    fn read(&mut self, db: &Db) -> Result<()> {
        let Some((text, words)) = self.saved.take() else { return Ok(()) };
        let words: String = match words {
            Some(words) => words,
            None => db
                .conn
                .prepare_cached("SELECT words FROM segments WHERE id = ?1")?
                .query_row([self.id], |r| r.get(0))?,
        };
        let (start, end) = (self.start, self.end);
        let mut words: Vec<Word> = serde_json::from_str(&words)?;
        if words.is_empty() {
            // A line saved without its word timings: its words at its own times.
            words = text.split_whitespace().map(|w| Word { text: w.to_string(), start, end }).collect();
        } else if !says(&text, &words) {
            // An import can correct a line's text and not its words. The index
            // has the text, and the transcript shows it: so it's found by it.
            words = retimed(&text, &words);
        }
        for (i, w) in words.iter().enumerate() {
            fold(&w.text, |t| self.terms.push((t, i)));
        }
        self.words = Rc::new(words);
        Ok(())
    }

    /// From its first word's start to its last word's end.
    fn span(&self) -> (f64, f64) {
        match (self.words.first(), self.words.last()) {
            (Some(a), Some(b)) => (a.start, b.end),
            _ => (self.start, self.end),
        }
    }
}

/// `terms` of a word or a text, each given to `f`; plain ASCII (most words) without
/// the table `terms` looks characters up in, the same terms faster.
fn fold(word: &str, mut f: impl FnMut(String)) {
    if word.is_ascii() {
        for t in word.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()) {
            f(t.to_ascii_lowercase());
        }
    } else {
        terms(word).into_iter().for_each(f);
    }
}

/// A text's terms, as the index has them (`fold`).
fn folded(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    fold(text, |t| out.push(t));
    out
}

/// A place in the stream: (line index in the stream, term index in the line).
type Place = (usize, usize);

/// A VOD's transcript as one stream of words, read a stretch at a time as
/// the anchors move through it: each line read and folded once however
/// many windows it's in.
struct Stream {
    vod_id: i64,
    position: i64,
    lines: Vec<Line>,
    /// How far the lines read reach: every line starting up to here.
    reached: f64,
    /// Every line before this one (by index) is read.
    read_to: usize,
    /// Where the exclusions are in the lines read, for `excluded`.
    minus: RefCell<Minus>,
}

/// The exclusions' occurrences in a stretch of a stream's lines, found once
/// as the windows move through it. Looking for them again in each window
/// read every word of the window again for every match, and a window of an
/// hour around each of thousands of lines took seconds.
#[derive(Default)]
struct Minus {
    /// The lines looked through, by index in the stream.
    lines: Range<usize>,
    /// Each exclusion's occurrences there, in the stream's order.
    found: Vec<Vec<Spot>>,
}

/// An occurrence of an exclusion: its first and last line (by index in the
/// stream), the latest any of its words starts and the earliest any ends.
struct Spot {
    first: usize,
    last: usize,
    latest_start: f64,
    earliest_end: f64,
}

impl Stream {
    fn new(vod_id: i64, position: i64) -> Stream {
        Stream { vod_id, position, lines: Vec::new(), reached: f64::MIN, read_to: 0, minus: RefCell::default() }
    }

    /// Reads the lines with words from `lo` to `hi` that aren't read yet.
    fn cover(&mut self, db: &Db, lo: f64, hi: f64) -> Result<()> {
        let last = self.lines.last().map(|l| (l.start, l.id));
        let mut stmt;
        let rows = match last {
            // On from the last line read.
            Some((start, id)) if lo <= self.reached => {
                if hi <= self.reached {
                    return Ok(());
                }
                stmt = db.conn.prepare_cached(
                    "SELECT id, start, end, text FROM segments
                     WHERE vod_id = ?1 AND (start, id) > (?2, ?3) AND start <= ?4 ORDER BY start, id",
                )?;
                stmt.query(params![self.vod_id, start, id, hi])?
            }
            // A fresh stretch, from the line `lo` falls in (the last to start by then).
            _ => {
                self.lines.clear();
                self.read_to = 0;
                *self.minus.get_mut() = Minus::default();
                stmt = db.conn.prepare_cached(
                    "SELECT id, start, end, text FROM segments
                     WHERE vod_id = ?1 AND start <= ?3 AND start >= coalesce(
                         (SELECT start FROM segments WHERE vod_id = ?1 AND start <= ?2 ORDER BY start DESC LIMIT 1), ?2)
                     ORDER BY start, id",
                )?;
                stmt.query(params![self.vod_id, lo, hi])?
            }
        };
        let mut rows = rows;
        while let Some(r) = rows.next()? {
            // The words, the most of a line to read, only once it's needed.
            self.lines.push(Line::new(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, None));
        }
        self.reached = self.reached.max(hi);
        Ok(())
    }

    /// The lines overlapping `lo..hi`, by index.
    fn overlapping(&self, lo: f64, hi: f64) -> Range<usize> {
        // Lines are in time order; one starting after `hi` ends the stretch.
        let first = self.lines.partition_point(|l| l.end < lo).saturating_sub(1);
        let last = first + self.lines[first..].partition_point(|l| l.start <= hi);
        first..last
    }

    /// The line with this start and id, by index: the lines are in that order.
    fn line_at(&self, start: f64, id: i64) -> Option<usize> {
        let at = self.lines.partition_point(|l| (l.start, l.id) < (start, id));
        self.lines.get(at).filter(|l| l.id == id).map(|_| at)
    }

    /// Reads the words of the lines overlapping `lo..hi`.
    fn read(&mut self, db: &Db, lo: f64, hi: f64) -> Result<()> {
        let range = self.overlapping(lo, hi);
        self.read_lines(db, range)
    }

    fn read_lines(&mut self, db: &Db, lines: Range<usize>) -> Result<()> {
        // A window moving on through lines all read reads only the new ones:
        // going over the hour's lines again for each of thousands took seconds.
        let joins = lines.start <= self.read_to;
        let from = if joins { lines.start.max(self.read_to) } else { lines.start };
        self.lines[from..lines.end.max(from)].iter_mut().try_for_each(|l| l.read(db))?;
        if joins {
            self.read_to = self.read_to.max(lines.end);
        }
        Ok(())
    }

    /// Whether the window `lo..hi` around anchor line `a` (by index) could hold
    /// a match, by which lines the pieces' other words are in (`lines_with`;
    /// a word not in it may be anywhere): a piece through the anchor word
    /// has all its words within as many lines of it as it has words, and
    /// every piece has its words in the window. If so, the lines a match
    /// through the line can be in: for a piece alone (whose exclusions are
    /// looked for apart, `excluded`), only those next to the anchor line.
    fn may_match(
        &self,
        a: usize,
        lo: f64,
        hi: f64,
        c: &Conjunction,
        anchor: &Anchor,
        lines_with: &LinesWith,
    ) -> Option<Range<usize>> {
        let lines = self.overlapping(lo, hi);
        if !lines.contains(&a) || !self.lines[a].has_terms {
            return None;
        }
        let has = |l: usize, key: &str| lines_with.get(key).is_none_or(|ids| ids.contains(&self.lines[l].id));
        let all_in = |p: &Piece, lines: &[usize]| {
            (0..p.terms.len()).all(|i| {
                let key = key(p, i);
                lines.iter().any(|&l| has(l, &key))
            })
        };
        let wordy = |l: &usize| self.lines[*l].has_terms;
        // A piece alone is in the lines near the anchor's, checked below: going
        // through all of a window of an hour for each anchor line is what took long.
        if c.pieces.len() > 1 {
            let window: Vec<usize> = lines.clone().filter(wordy).collect();
            if !c.pieces.iter().all(|p| all_in(p, &window)) {
                return None;
            }
        }
        let own = anchor.key();
        let near = |p: &Piece| {
            let n = p.terms.len() - 1;
            let mut near: Vec<usize> = (lines.start..a).rev().filter(wordy).take(n).collect();
            near.reverse();
            near.push(a);
            near.extend((a + 1..lines.end).filter(wordy).take(n));
            near
        };
        // A piece can hold the anchor word as one of its words, or as the start of the word being typed.
        let through = |p: &&Piece| {
            (0..p.terms.len()).any(|i| {
                let k = key(p, i);
                k == own || (!anchor.prefix && k.ends_with('*') && anchor.term.starts_with(&p.terms[i]))
            })
        };
        if !c.pieces.iter().filter(through).any(|p| all_in(p, &near(p))) {
            return None;
        }
        match &c.pieces[..] {
            [p] => {
                let near = near(p);
                Some(near[0]..near[near.len() - 1] + 1)
            }
            _ => Some(lines),
        }
    }

    fn term(&self, (l, t): Place) -> &str {
        &self.lines[l].terms[t].0
    }

    fn word(&self, (l, t): Place) -> &Word {
        &self.lines[l].words[self.lines[l].terms[t].1]
    }

    /// The places whose words overlap `lo..hi`, in order, in lines `scope`
    /// (which are read).
    fn places(&self, lo: f64, hi: f64, scope: &Range<usize>) -> Vec<Place> {
        let mut out = Vec::new();
        let lines = self.overlapping(lo, hi);
        for l in lines.start.max(scope.start)..lines.end.min(scope.end) {
            let line = &self.lines[l];
            debug_assert!(line.saved.is_none(), "a line matched before it's read");
            for (t, &(_, w)) in line.terms.iter().enumerate() {
                let word = &line.words[w];
                if word.end >= lo && word.start <= hi {
                    out.push((l, t));
                }
            }
        }
        out
    }

    /// Each occurrence of `piece` in `places`, as a range of indices into it.
    fn occurrences(&self, places: &[Place], piece: &Piece) -> Vec<Range<usize>> {
        let n = piece.terms.len();
        let mut out = Vec::new();
        for i in 0..places.len().saturating_sub(n - 1) {
            let found = piece.terms.iter().enumerate().all(|(j, q)| {
                let t = self.term(places[i + j]);
                if piece.prefix && j == n - 1 { t.starts_with(q.as_str()) } else { t == q }
            });
            if found {
                out.push(i..i + n);
            }
        }
        out
    }

    fn span(&self, places: &[Place], r: &Range<usize>) -> (f64, f64) {
        (self.word(places[r.start]).start, self.word(places[r.end - 1]).end)
    }

    /// Whether any of `not` is in the window centred on `start..end`: the
    /// match widened equally on both sides to the window's full size.
    /// The window's lines are read.
    fn excluded(&self, not: &[Piece], start: f64, end: f64, within: f64) -> bool {
        let centre = (start + end) / 2.0;
        let (lo, hi) = (centre - within / 2.0, centre + within / 2.0);
        let lines = self.overlapping(lo, hi);
        #[cfg(test)]
        if tests::EACH_WINDOW.get() {
            let places = self.places(lo, hi, &lines);
            return not.iter().any(|p| !self.occurrences(&places, p).is_empty());
        }
        let mut minus = self.minus.borrow_mut();
        self.look_through(&mut minus, not, lines.clone());
        // An occurrence in the window's lines with every word in its time.
        minus.found.iter().any(|spots| {
            let from = spots.partition_point(|s| s.first < lines.start);
            spots[from..]
                .iter()
                .take_while(|s| s.first < lines.end)
                .any(|s| s.last < lines.end && s.earliest_end >= lo && s.latest_start <= hi)
        })
    }

    /// Finds the exclusions in `lines` (which are read) not looked through
    /// yet. The windows move on through the stream, so each next one mostly
    /// overlaps what was looked through: only the lines past it are new. One
    /// that doesn't starts the stretch again.
    fn look_through(&self, minus: &mut Minus, not: &[Piece], lines: Range<usize>) {
        if minus.found.len() != not.len() || lines.start < minus.lines.start || lines.start > minus.lines.end {
            *minus = Minus { lines: lines.start..lines.start, found: not.iter().map(|_| Vec::new()).collect() };
        }
        let seen = minus.lines.end;
        if lines.end <= seen {
            return;
        }
        // An occurrence ending in the new lines can begin in those looked
        // through: up to the longest exclusion's words, less one, back.
        let longest = not.iter().map(|p| p.terms.len()).max().unwrap_or(1);
        let (mut from, mut back) = (seen, 0);
        while from > minus.lines.start && back + 1 < longest {
            from -= 1;
            back += self.lines[from].terms.len();
        }
        let mut places: Vec<Place> = Vec::new();
        for l in from..lines.end {
            debug_assert!(self.lines[l].saved.is_none(), "a line looked through before it's read");
            places.extend((0..self.lines[l].terms.len()).map(|t| (l, t)));
        }
        for (p, spots) in not.iter().zip(&mut minus.found) {
            for r in self.occurrences(&places, p) {
                let (first, last) = (places[r.start].0, places[r.end - 1].0);
                // Those ending before the new lines are found already.
                if last < seen {
                    continue;
                }
                let words = || places[r.clone()].iter().map(|&place| self.word(place));
                spots.push(Spot {
                    first,
                    last,
                    latest_start: words().map(|w| w.start).fold(f64::NEG_INFINITY, f64::max),
                    earliest_end: words().map(|w| w.end).fold(f64::INFINITY, f64::min),
                });
            }
        }
        minus.lines.end = lines.end;
    }

    /// The best match through each of the anchor words of line `l` (by
    /// index): every piece once, the span within the window; `left_out` if
    /// something excluded is near it. With `taken`, `c` has its words apart.
    fn matches(
        &self,
        l: usize,
        anchor: &Anchor,
        c: &Conjunction,
        within: f64,
        scope: Range<usize>,
        taken: Option<&Taken>,
    ) -> Vec<Candidate> {
        let mut out = Vec::new();
        for (t, (term, _)) in self.lines[l].terms.iter().enumerate() {
            let is_anchor = if anchor.prefix { term.starts_with(&anchor.term) } else { *term == anchor.term };
            if !is_anchor {
                continue;
            }
            let best = match taken {
                None => self.whole((l, t), c, within, &scope),
                Some(taken) => self.apart((l, t), c, within, &scope, taken),
            };
            let Some(best) = best else { continue };
            let (start, end) = self.extent(&best.places, &best.set);
            let left_out = !c.not.is_empty() && self.excluded(&c.not, start, end, within);
            out.push(self.candidate(&best, start, end, left_out));
        }
        out
    }

    /// The places a match through `at` can have, a window's size either side
    /// of it, and which of them it is.
    fn around(&self, at: Place, within: f64, scope: &Range<usize>) -> Option<(Vec<Place>, usize)> {
        let word = self.word(at);
        let places = self.places(word.end - within, word.start + within, scope);
        let at = places.iter().position(|&p| p == at)?;
        Some((places, at))
    }

    /// The tightest match through `at` of `c`'s pieces as they are.
    fn whole(&self, at: Place, c: &Conjunction, within: f64, scope: &Range<usize>) -> Option<Best> {
        let (places, at) = self.around(at, within, scope)?;
        let found: Vec<Vec<Range<usize>>> = c.pieces.iter().map(|p| self.occurrences(&places, p)).collect();
        let (_, set) = self.through(&places, &found, &vec![false; found.len()], at, within)?;
        Some(Best { fit: Fit::Exact, places, set })
    }

    /// The best match through `at` of `c`, whose unquoted words are pieces of
    /// their own, in none of the words `taken`: near each other
    /// (`DEFAULT_WITHIN`), the tightest in the order typed, else the tightest
    /// in any; else the tightest in the rest of a wider window. That one is
    /// looked through a part at a time, as common words are mostly near: a
    /// set that spans no more than the part looked in is the tightest in all
    /// of it.
    fn apart(&self, at: Place, c: &Conjunction, within: f64, scope: &Range<usize>, taken: &Taken) -> Option<Best> {
        let free = |&(l, t): &Place| !taken.contains(&(self.lines[l].id, self.lines[l].terms[t].1));
        if !free(&at) {
            return None;
        }
        let in_turn: Vec<bool> = c.pieces.iter().map(|p| p.follows).collect();
        let any = vec![false; in_turn.len()];
        let mut size = within.min(DEFAULT_WITHIN);
        loop {
            let (places, at) = self.around(at, size, scope)?;
            let mut found: Vec<Vec<Range<usize>>> = c.pieces.iter().map(|p| self.occurrences(&places, p)).collect();
            for occurrences in &mut found {
                occurrences.retain(|r| places[r.clone()].iter().all(free));
            }
            if found.iter().all(|occurrences| !occurrences.is_empty()) {
                let tightest = |turns: &[bool]| {
                    let (span, set) = self.through(&places, &found, turns, at, size)?;
                    (span <= size + HAIR).then_some(set)
                };
                let best = if size > DEFAULT_WITHIN {
                    tightest(&any).map(|set| (Fit::Far, set))
                } else if let Some(set) = tightest(&in_turn) {
                    Some((Fit::InOrder, set))
                } else {
                    tightest(&any).map(|set| (Fit::AnyOrder, set))
                };
                if let Some((fit, set)) = best {
                    return Some(Best { fit, places, set });
                }
            }
            if size >= within {
                return None;
            }
            size = (size * 4.0).min(within);
        }
    }

    /// From the first of a set's words' start to the last one's end.
    fn extent(&self, places: &[Place], set: &[Range<usize>]) -> (f64, f64) {
        set.iter()
            .map(|r| self.span(places, r))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (start, end)| (a.min(start), b.max(end)))
    }

    /// The tightest set through the place numbered `at`, and its span: each
    /// piece's occurrence there, with the others around it. `turns`: whether
    /// each piece has to come after the one before it.
    fn through(
        &self,
        places: &[Place],
        found: &[Vec<Range<usize>>],
        turns: &[bool],
        at: usize,
        within: f64,
    ) -> Option<(f64, Vec<Range<usize>>)> {
        let in_turn = turns.contains(&true);
        let same = |j: usize| if in_turn { None } else { found[..j].iter().position(|f| *f == found[j]) };
        let pieces = Pieces { found, turns, same: (0..found.len()).map(|j| same(j).unwrap_or(j)).collect() };
        let mut best: Option<(f64, Vec<Range<usize>>)> = None;
        for (k, occurrences) in found.iter().enumerate().filter(|&(k, _)| pieces.same[k] == k) {
            for fixed in occurrences.iter().filter(|r| r.contains(&at)) {
                if let Some(set) = self.tightest(places, &pieces, k, fixed, within)
                    && best.as_ref().is_none_or(|(span, _)| set.0 < *span)
                {
                    best = Some(set);
                }
            }
        }
        best
    }

    /// The occurrences, one per piece, with piece `k`'s `fixed`, spanning the
    /// least time; None if no such set fits in the window. Each start of an
    /// occurrence before the fixed one's (and its own) is tried as the
    /// match's first word; for it, the pieces take the occurrences from there
    /// on that end soonest, no two sharing a word (`"nice" "nice"` is two of
    /// them).
    fn tightest(
        &self,
        places: &[Place],
        pieces: &Pieces,
        k: usize,
        fixed: &Range<usize>,
        within: f64,
    ) -> Option<(f64, Vec<Range<usize>>)> {
        let Pieces { found, turns, same } = pieces;
        // Times are seconds as floats: a hair over the window is in it.
        let within = within + HAIR;
        let (fixed_start, fixed_end) = self.span(places, fixed);
        let mixed = places.windows(2).any(|two| {
            let (a, b) = (self.word(two[0]), self.word(two[1]));
            b.start < a.start || b.end < a.end
        });
        // (One that comes after another isn't the first, unless lines overlap.)
        let mut firsts: Vec<f64> = found
            .iter()
            .enumerate()
            .filter(|&(j, _)| same[j] == j && (mixed || !turns[j]))
            .flat_map(|(_, occurrences)| occurrences)
            .map(|r| self.span(places, r).0)
            .filter(|&s| s < fixed_start && s >= fixed_end - within)
            .collect();
        firsts.push(fixed_start);
        // Whether piece `j` has to come somewhere before the fixed one.
        let before = |j: usize| j < k && turns[j + 1..=k].iter().all(|&turn| turn);
        // Each piece's occurrences that share no word with the fixed one. Of
        // pieces with the same ones, each takes one after the last one's, in
        // the order they're tried: any other way round is the same match.
        let choices: Vec<Choices> = found
            .iter()
            .enumerate()
            .map(|(j, occurrences)| {
                let mut timed: Vec<Timed> = occurrences
                    .iter()
                    .filter(|r| !self.share(places, fixed, r) && !(before(j) && r.end > fixed.start))
                    .map(|r| {
                        let (start, end) = self.span(places, r);
                        Timed { start, end, range: r.clone() }
                    })
                    .collect();
                timed.sort_by(|a, b| a.end.total_cmp(&b.end));
                let alike = (0..j).rev().find(|&i| i != k && same[i] == same[j]);
                Choices { timed, alike, in_turn: turns[j] }
            })
            .collect();
        let mut best: Option<(f64, Vec<Range<usize>>)> = None;
        for first in firsts {
            let mut chosen: Vec<Option<Range<usize>>> = vec![None; found.len()];
            chosen[k] = Some(fixed.clone());
            let mut soonest = None;
            let mut budget = MOST_TRIES;
            let window = Window { start: first, end: first + within, mixed };
            self.assign(places, &choices, &mut chosen, 0, fixed_end, window, &mut soonest, &mut budget);
            if let Some((end, set)) = soonest {
                let span = end - first;
                if best.as_ref().is_none_or(|(s, _)| span < *s) {
                    best = Some((span, set));
                }
            }
        }
        best
    }

    /// Gives pieces `j` on, those not `chosen` yet, the occurrences in `window`
    /// that end soonest with none sharing a word with another chosen; the set
    /// ending soonest (and its end) into `best`. Each piece's occurrences
    /// are tried soonest-ending first. Whether one was passed over for an
    /// earlier piece's (a word both have, or in turn where lines overlap): if
    /// none was, each piece has its soonest, and no other choice before them
    /// ends sooner, so the rest are passed over at once. Where some were, at
    /// most `budget` occurrences are tried in all.
    #[allow(clippy::too_many_arguments)]
    fn assign(
        &self,
        places: &[Place],
        choices: &[Choices],
        chosen: &mut Vec<Option<Range<usize>>>,
        j: usize,
        end: f64,
        window: Window,
        best: &mut Option<(f64, Vec<Range<usize>>)>,
        budget: &mut usize,
    ) -> bool {
        if j == choices.len() {
            if best.as_ref().is_none_or(|(e, _)| end < *e) {
                *best = Some((end, chosen.iter().map(|c| c.clone().expect("every piece chosen")).collect()));
            }
            return false;
        }
        if chosen[j].is_some() {
            return self.assign(places, choices, chosen, j + 1, end, window, best, budget);
        }
        let Choices { timed, alike, in_turn } = &choices[j];
        // The last one taken of the same occurrences, as they're sorted.
        let last = alike.and_then(|i| chosen[i].as_ref()).map(|r| (self.span(places, r).1, r.start));
        let from = if *in_turn { chosen[j - 1].as_ref().map_or(0, |r| r.end) } else { 0 };
        let mut passed_over = false;
        for t in timed {
            if t.start < window.start || last.is_some_and(|last| (t.end, t.range.start) <= last) {
                continue;
            }
            if t.range.start < from {
                passed_over |= window.mixed;
                continue;
            }
            let e = end.max(t.end);
            // Sorted by their ends: none after this one ends any sooner, nor fits.
            if t.end > window.end || best.as_ref().is_some_and(|(b, _)| e >= *b) || *budget == 0 {
                break;
            }
            *budget -= 1;
            if chosen.iter().flatten().any(|c| self.share(places, c, &t.range)) {
                passed_over = true;
                continue;
            }
            chosen[j] = Some(t.range.clone());
            let below = self.assign(places, choices, chosen, j + 1, e, window, best, budget);
            chosen[j] = None;
            if !below {
                break;
            }
            passed_over = true;
        }
        passed_over
    }

    /// Whether occurrences `a` and `b` have a word in common.
    fn share(&self, places: &[Place], a: &Range<usize>, b: &Range<usize>) -> bool {
        let word = |i: usize| {
            let (l, t) = places[i];
            (l, self.lines[l].terms[t].1)
        };
        a.clone().any(|i| b.clone().any(|j| word(i) == word(j)))
    }

    /// The match a set of occurrences makes: the lines from its first word's
    /// to its last's, each piece's words marked.
    fn candidate(&self, best: &Best, start: f64, end: f64, left_out: bool) -> Candidate {
        let matched: Vec<Place> = best.set.iter().flat_map(|r| best.places[r.clone()].iter().copied()).collect();
        let first = matched.iter().map(|p| p.0).min().expect("pieces have words");
        let last = matched.iter().map(|p| p.0).max().expect("pieces have words");
        let words: Vec<(i64, usize)> =
            matched.iter().map(|&(l, t)| (self.lines[l].id, self.lines[l].terms[t].1)).collect();
        let marked = matched.iter().map(|&(l, t)| (l - first, self.lines[l].terms[t].1)).collect();
        let lines = self.lines[first..=last].iter().map(|l| (l.id, l.words.clone())).collect();
        let found = Found {
            position: self.position,
            vod_id: self.vod_id,
            source: Source::Speech,
            time: start,
            end,
            lines,
            marked,
            fit: best.fit,
            author: None,
            color: None,
        };
        Candidate { start, words, found, left_out }
    }
}

/// `words`, those numbered `marked` the match's, with each long stretch between
/// two of them cut to its ends (`MOST_BETWEEN`), and where the marked are then.
fn shortened(words: &[&Word], marked: &[usize]) -> (Vec<Word>, Vec<usize>) {
    let mut out: Vec<Word> = Vec::new();
    let mut marks = Vec::new();
    // The first word not in `out` yet.
    let mut from = 0;
    for (i, &m) in marked.iter().enumerate() {
        if i > 0 && m - marked[i - 1] - 1 > MOST_BETWEEN {
            out.extend(words[from..=marked[i - 1] + ENDS_SHOWN].iter().copied().cloned());
            out.push(Word { text: "…".into(), start: 0.0, end: 0.0 });
            from = m - ENDS_SHOWN;
        }
        marks.push(out.len() + m - from);
    }
    out.extend(words[from..].iter().copied().cloned());
    (out, marks)
}

/// Renders words as text runs, marking the matched ranges.
pub(crate) fn highlight(words: &[Word], ranges: &[(usize, usize)]) -> Vec<TextPart> {
    let mut parts: Vec<TextPart> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let hit = ranges.iter().any(|&(a, b)| i >= a && i <= b);
        let sep = if i == 0 { "" } else { " " };
        match parts.last_mut() {
            Some(p) if p.hit == hit => {
                p.text.push_str(sep);
                p.text.push_str(&w.text);
            }
            // Keep spaces out of highlighted runs so the marks hug the words.
            Some(p) if hit => {
                p.text.push_str(sep);
                parts.push(TextPart { text: w.text.clone(), hit });
            }
            _ => parts.push(TextPart { text: format!("{sep}{}", w.text), hit }),
        }
    }
    parts
}

#[cfg(test)]
pub(crate) mod tests;
