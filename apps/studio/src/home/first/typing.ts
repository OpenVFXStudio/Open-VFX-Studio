// @ts-nocheck From our website's first screen (lib/film/typing.ts, checked and tested there with three's types, which OVS does not carry).
// What is typed, as strokes on the film: one letter to a frame. Pure.

/** One thing to do: print a letter into frame `at` of the words, print over it, or clear it again. */
export type Stroke = { do: 'print' | 'over'; at: number; char: string } | { do: 'clear'; at: number };

export const letters = (text: string) => [...text.normalize('NFC').trimStart()];

/**
 * What turns the words on the film into the words in the field. A letter that is still being put together (Korean, Japanese)
 * is printed over in its own frame; anything else that changed is taken back to there and printed anew.
 */
export function strokes(had: readonly string[], now: readonly string[]): Stroke[] {
  const out: Stroke[] = [];
  let same = 0;
  while (same < now.length && same < had.length && now[same] === had[same]) same++;
  if (same === had.length - 1 && now.length >= had.length) {
    out.push({ do: 'over', at: same, char: now[same] });
    same++;
  } else for (let i = had.length - 1; i >= same; i--) out.push({ do: 'clear', at: i });
  for (let i = same; i < now.length; i++) out.push({ do: 'print', at: i, char: now[i] });
  return out;
}

/** What the film shows after these strokes; for whoever wants to know, and for the tests. */
export function played(had: readonly string[], list: readonly Stroke[]): string[] {
  const out = [...had];
  for (const s of list) {
    if (s.do === 'clear') out.length = Math.min(out.length, s.at);
    else out[s.at] = s.char;
  }
  return out;
}

/** The frame that must stand at the gate for a title of this many letters to stand with its middle there. */
export const middle = (first: number, count: number) => first + Math.floor(count / 2);
