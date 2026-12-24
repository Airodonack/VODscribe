// Text onto lines no wider than a width, as measured by the caller (a
// canvas's measureText), for what's drawn over the player (screenOverlay.ts).

/** `word` by the characters it's read as, so an emoji isn't cut in two, nor a
 *  flag or a family (several, joined), nor an accent from its letter. An older
 *  macOS's web view can't tell them: by code point there. */
const characters = (word: string): string[] =>
  "Segmenter" in Intl ? Array.from(new Intl.Segmenter().segment(word), (s) => s.segment) : Array.from(word);

/** `text`'s words onto lines no wider than `most` by `width`; a word wider
 *  than that alone is broken where it has to be, rather than run over. */
export function wrapWith(text: string, most: number, width: (s: string) => number): string[] {
  const lines: string[] = [];
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const last = lines.at(-1);
    if (last !== undefined && width(`${last} ${word}`) <= most) {
      lines[lines.length - 1] = `${last} ${word}`;
      continue;
    }
    let rest = characters(word);
    while (width(rest.join("")) > most && rest.length > 1) {
      // The longest start of it that fits (at least a character).
      let n = 1;
      while (n < rest.length && width(rest.slice(0, n + 1).join("")) <= most) n++;
      lines.push(rest.slice(0, n).join(""));
      rest = rest.slice(n);
    }
    lines.push(rest.join(""));
  }
  return lines;
}
