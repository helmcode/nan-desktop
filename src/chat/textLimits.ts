/// <reference lib="es2022.intl" />

export interface ExtractedText {
  text: string;
  truncated: boolean;
}

/// Count Unicode scalars like Rust's chars(), stopping once the budget is exceeded.
export function scalarLength(text: string, limit = Infinity): number {
  let count = 0;
  for (const _scalar of text) {
    if (++count > limit) break;
  }
  return count;
}

let segmenter: Intl.Segmenter | undefined;

function graphemeAt(text: string, offset: number) {
  segmenter ??= new Intl.Segmenter(undefined, { granularity: "grapheme" });
  return segmenter.segment(text).containing(offset);
}

/// Keep whitespace joined to a non-whitespace grapheme. Unicode
/// White_Space matches Rust's char::is_whitespace.
export function trimDocumentWhitespace(text: string, sides: "end" | "both"): string {
  let start = 0;
  let end = text.length;
  const whitespace = /\p{White_Space}/u;
  while (end > 0 && whitespace.test(text[end - 1])) end--;
  if (end === 0) return "";
  if (end < text.length) {
    const last = graphemeAt(text, end - 1);
    end = last ? last.index + last.segment.length : text.length;
  }
  if (sides === "both") {
    const first = text.search(/\P{White_Space}/u);
    if (first > 0) start = graphemeAt(text, first)?.index ?? 0;
  }
  return text.slice(start, end);
}

/// Find the UTF-16 offset of the first omitted scalar, then back up to
/// the start of its grapheme if the budget falls inside one.
export function wholePrefix(text: string, limit: number): string {
  if (text.length <= limit) return text;
  let offset = 0;
  let count = 0;
  for (const scalar of text) {
    if (count === limit) {
      return text.slice(0, graphemeAt(text, offset)?.index ?? 0);
    }
    offset += scalar.length;
    count++;
  }
  return text;
}
