// @ts-nocheck From our website's first screen (lib/film/beat.ts, checked and tested there with three's types, which OVS does not carry).
// How often this screen shows a new picture. Low Power Mode, and some browsers, give a page 30 frames a second: each then
// takes twice as long, and nothing is slow.

/** The time from one picture to the next, in seconds. */
export const beat = { s: 1 / 60 };

/** Told how long frames took in which nothing was drawn yet, in seconds. The quick ones say it: the others had work in them. */
export function listen(frames: readonly number[]): number {
  if (frames.length < 8) return beat.s;
  const quick = [...frames].sort((a, b) => a - b)[frames.length >> 2];
  return (beat.s = quick > 0.029 && quick < 0.038 ? 1 / 30 : 1 / 60);
}
/** The longest a frame may take before it is too long here: `most` seconds, where the screen is as quick as that. */
export const longest = (most: number) => Math.max(most, beat.s * 1.3);
