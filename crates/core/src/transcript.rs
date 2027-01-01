use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

mod unicode61;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub words: Vec<Word>,
}

/// Punctuation that makes no sound of its own ("%" and "$" are said).
const SILENT: &str = ".,?!:;…¡¿'-";

/// Merges sub-word tokens into words. Parakeet marks the start of a word with
/// a leading space, given as a token of its own before what it has no such
/// token for: digits, currency signs, some capitals ("in 20" is " in", " ",
/// "2", "0", and "M1" is " M", "1"). Punctuation tokens attach to the
/// preceding word, which ends where its last sound does: the model often
/// gives a sentence's full stop only once someone speaks again. What the model
/// has no letter for (the "&" of "Q&A") it gives as a token named `<unk>`, as it
/// names the others that are no text: those are left out.
pub fn tokens_to_words(tokens: &[String], starts: &[f32], durations: Option<&[f32]>, offset: f64) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    // When a space given alone came, till the token it's the space of.
    let mut space: Option<f64> = None;
    for (i, (token, &start)) in tokens.iter().zip(starts).enumerate() {
        let start = offset + start as f64;
        let end = match durations.and_then(|d| d.get(i)) {
            Some(&d) => start + d as f64,
            None => starts.get(i + 1).map_or(start + 0.1, |&s| offset + s as f64),
        };
        let text = token.trim_start();
        if text.is_empty() {
            space = space.or(Some(start));
            continue;
        }
        if text.starts_with('<') && text.ends_with('>') {
            continue;
        }
        let starts_word = token.starts_with(' ') || space.is_some() || words.is_empty();
        let start = space.take().unwrap_or(start);
        match words.last_mut() {
            Some(w) if !starts_word => {
                w.text.push_str(text);
                if !text.chars().all(|c| SILENT.contains(c)) {
                    w.end = end;
                }
            }
            _ => words.push(Word { text: text.to_string(), start, end }),
        }
    }
    words
}

/// Groups a stream of words into sentence-sized segments for indexing.
pub struct Segmenter {
    current: Vec<Word>,
}

const MAX_WORDS: usize = 40;
/// A pause longer than this ends a line.
pub(crate) const MAX_GAP: f64 = 1.5;

impl Segmenter {
    pub fn new() -> Self {
        Self { current: Vec::new() }
    }

    pub fn push(&mut self, words: Vec<Word>) -> Vec<Segment> {
        let mut out = Vec::new();
        for word in words {
            if let Some(last) = self.current.last()
                && word.start - last.end > MAX_GAP
            {
                out.extend(self.flush());
            }
            let ends_sentence = word.text.ends_with(['.', '?', '!', '…']);
            self.current.push(word);
            if (ends_sentence && self.current.len() >= 3) || self.current.len() >= MAX_WORDS {
                out.extend(self.flush());
            }
        }
        out
    }

    pub fn finish(mut self) -> Option<Segment> {
        self.flush()
    }

    /// Where the words held back for the next segment start, if any: what's
    /// before is all in the segments given out.
    pub fn pending_start(&self) -> Option<f64> {
        self.current.first().map(|w| w.start)
    }

    fn flush(&mut self) -> Option<Segment> {
        if self.current.is_empty() {
            return None;
        }
        let words = std::mem::take(&mut self.current);
        let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        Some(Segment { start: words[0].start, end: words[words.len() - 1].end, text, words })
    }
}

impl Default for Segmenter {
    fn default() -> Self {
        Self::new()
    }
}

/// What's left of a line, `text`, with only those of its `words` that are
/// `kept`: `text` itself with all of them, or its own parts (`parts_of`), so
/// it's spaced and punctuated as it was in any language. A line whose words
/// aren't what it says (an import may correct the text and not the words)
/// has the words, apart if its own are and they bring no space themselves.
pub(crate) fn text_of(text: &str, words: &[Word], kept: impl Fn(&Word) -> bool) -> String {
    if words.iter().all(&kept) {
        return text.trim().to_string();
    }
    let left = match parts_of(text, words) {
        Some(parts) => words.iter().zip(parts).filter(|&(w, _)| kept(w)).map(|(_, part)| part).collect::<String>(),
        None => {
            let bare = words.iter().all(|w| w.text.trim() == w.text);
            let between = if bare && text.trim().contains(char::is_whitespace) { " " } else { "" };
            words.iter().filter(|&w| kept(w)).map(|w| w.text.as_str()).collect::<Vec<_>>().join(between)
        }
    };
    left.trim().to_string()
}

/// `text` in as many parts as `words`, each a word of it with the
/// punctuation that touches it (an opening bracket goes with the word
/// after) and the space before. None if it isn't those
/// words in order, with only space and punctuation around them.
fn parts_of<'a>(text: &'a str, words: &[Word]) -> Option<Vec<&'a str>> {
    let mut parts = Vec::with_capacity(words.len());
    // Where the part being read starts, and where its word ends.
    let (mut start, mut end) = (0, 0);
    for (i, word) in words.iter().enumerate() {
        let word = word.text.trim();
        let at = end + text[end..].find(word)?;
        let gap = &text[end..at];
        if gap.contains(char::is_alphanumeric) {
            return None;
        }
        if i > 0 {
            let next = end + gap.find(|c: char| c.is_whitespace() || "「『（《【([{".contains(c)).unwrap_or(gap.len());
            parts.push(&text[start..next]);
            start = next;
        }
        end = at + word.len();
    }
    parts.push(&text[start..]);
    (!text[end..].contains(char::is_alphanumeric)).then_some(parts)
}

/// Whether `words` are what `text` says, as the search index reads both:
/// the same terms (`terms`) in the same order.
pub(crate) fn says(text: &str, words: &[Word]) -> bool {
    // As a transcription saves its lines, the words with a space between:
    // seen without making terms of every line a search reads.
    let mut rest = text;
    let joined = words.iter().enumerate().all(|(i, w)| {
        let space = if i == 0 { "" } else { " " };
        let after = rest.strip_prefix(space).and_then(|r| r.strip_prefix(w.text.as_str()));
        rest = after.unwrap_or(rest);
        after.is_some()
    });
    (joined && rest.is_empty()) || words.iter().flat_map(|w| terms(&w.text)).eq(terms(text))
}

/// A line's words as its `text` has them, for a line to be saved: `words`
/// themselves, or where they aren't its parts (`parts_of`), as in one whose
/// text was corrected after they were timed, its own at their times. What
/// goes by the words then says what the transcript does: captions, a clip's
/// name, what's left of a line cut in an edit.
pub(crate) fn words_of(text: &str, words: &[Word]) -> Vec<Word> {
    if words.is_empty() || parts_of(text, words).is_some() { words.to_vec() } else { retimed(text, words) }
}

/// The words of `text`, as its spaces part them, at the times of `words`,
/// which there are some of: for a line they aren't what it says (`says`).
/// One for one where they're as many, else each at its share of theirs, in
/// order.
pub(crate) fn retimed(text: &str, words: &[Word]) -> Vec<Word> {
    let own: Vec<&str> = text.split_whitespace().collect();
    let (n, of) = (own.len(), words.len());
    let word = |(i, text): (usize, &&str)| Word {
        text: text.to_string(),
        start: words[i * of / n].start,
        end: words[((i + 1) * of).div_ceil(n) - 1].end,
    };
    own.iter().enumerate().map(word).collect()
}

/// Splits text into the terms the search index makes of it: SQLite's
/// `unicode61 remove_diacritics 2` tokenizer, character by character, so
/// lowercase, accents off Latin letters, and every other script as written.
/// A search's words reach the index as these terms, and FTS matches are
/// found again inside a segment by them.
pub fn terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut term = String::new();
    for c in text.chars() {
        match fold(c) {
            Fold::Into(f) => term.push(f),
            Fold::Dropped => {}
            Fold::Parts => {
                if !term.is_empty() {
                    out.push(std::mem::take(&mut term));
                }
            }
        }
    }
    if !term.is_empty() {
        out.push(term);
    }
    out
}

/// Whether `text` has any `terms`.
pub(crate) fn has_terms(text: &str) -> bool {
    text.chars().any(|c| matches!(fold(c), Fold::Into(_)))
}

/// What a character is to the index's tokenizer.
enum Fold {
    /// It parts words.
    Parts,
    /// It's left out of the word it's in (a combining accent).
    Dropped,
    /// It's this in its word.
    Into(char),
}

fn fold(c: char) -> Fold {
    if c.is_ascii() {
        return if c.is_ascii_alphanumeric() { Fold::Into(c.to_ascii_lowercase()) } else { Fold::Parts };
    }
    let n = c as u32;
    let parts = unicode61::SEPARATORS.binary_search_by(|&(a, b)| {
        if b < n {
            Ordering::Less
        } else if a > n {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    if parts.is_ok() {
        return Fold::Parts;
    }
    match unicode61::FOLDS.binary_search_by_key(&n, |&(from, _)| from) {
        Ok(i) => char::from_u32(unicode61::FOLDS[i].1).filter(|&f| f != '\0').map_or(Fold::Dropped, Fold::Into),
        Err(_) => Fold::Into(c),
    }
}

/// Whether a search's last term matches as a prefix (so results update while
/// typing): only once it's two characters or more, since one begins too many
/// words to look through. The website demo's search does the same (query.ts).
pub fn last_is_prefix(terms: &[String]) -> bool {
    terms.last().is_some_and(|t| t.chars().count() >= 2)
}

/// Finds each occurrence of `query` (a phrase whose last term may be a prefix)
/// in `words`, returning inclusive word-index ranges.
pub fn find_phrase(words: &[Word], query: &[String], last_is_prefix: bool) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    // Flatten words into terms, remembering which word each term came from.
    let mut flat: Vec<(String, usize)> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        flat.extend(terms(&w.text).into_iter().map(|t| (t, i)));
    }
    let mut hits = Vec::new();
    let n = query.len();
    let mut i = 0;
    while i + n <= flat.len() {
        let matched = query.iter().enumerate().all(|(j, q)| {
            let t = &flat[i + j].0;
            if last_is_prefix && j == n - 1 { t.starts_with(q.as_str()) } else { t == q }
        });
        if matched {
            hits.push((flat[i].1, flat[i + n - 1].1));
            i += n;
        } else {
            i += 1;
        }
    }
    hits
}

/// A caption: words shown together over the picture, at most two short lines.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Characters a cue holds: two lines of the usual subtitle width.
const CUE_CHARS: usize = 84;
/// A cue ends at a pause this long, or once it has been up this long.
const CUE_GAP: f64 = 1.0;
const CUE_LONGEST: f64 = 6.0;
/// How long a cue stays up after its last word, unless the next one comes first.
pub const CUE_HOLD: f64 = 0.6;

/// Captions for `segments`, cut from their words: at a sentence's end, at a
/// pause, before running past `CUE_CHARS`, or at a comma once a line is full.
pub fn cues(segments: &[Segment]) -> Vec<Cue> {
    let mut out: Vec<Cue> = Vec::new();
    for segment in segments {
        if segment.words.is_empty() {
            out.push(Cue { start: segment.start, end: segment.end, text: segment.text.clone() });
            continue;
        }
        let mut current: Vec<&Word> = Vec::new();
        let len = |words: &[&Word]| words.iter().map(|w| w.text.chars().count() + 1).sum::<usize>();
        for word in &segment.words {
            if let (Some(first), Some(last)) = (current.first(), current.last()) {
                let full = len(&current) + word.text.chars().count() > CUE_CHARS;
                let pause = word.start - last.end > CUE_GAP;
                let long = word.end - first.start > CUE_LONGEST;
                let comma = last.text.ends_with([',', ';', ':']) && len(&current) > CUE_CHARS / 2;
                if full || pause || long || comma {
                    out.push(cue(&current));
                    current.clear();
                }
            }
            current.push(word);
            if word.text.ends_with(['.', '?', '!', '…']) {
                out.push(cue(&current));
                current.clear();
            }
        }
        if !current.is_empty() {
            out.push(cue(&current));
        }
    }
    // Held a moment after the last word, but never over the next cue.
    for i in 0..out.len() {
        let next = out.get(i + 1).map_or(f64::INFINITY, |c| c.start);
        out[i].end = (out[i].end + CUE_HOLD).min(next).max(out[i].start);
    }
    out
}

fn cue(words: &[&Word]) -> Cue {
    let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    Cue { start: words[0].start, end: words[words.len() - 1].end, text }
}

#[cfg(test)]
mod tests;
