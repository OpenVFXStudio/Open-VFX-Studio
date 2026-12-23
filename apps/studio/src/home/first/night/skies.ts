// @ts-nocheck From our website's first screen (lib/film/skies.ts, checked and tested there with three's types, which OVS does not carry).
// Where the moon over the first screen and the ringed planet over the dunes stand, so that all of them is in the window,
// whatever its form. Places are in heights of the picture, from its middle, up; worlds.ts draws them, SHIFT away from where
// they are on the film; components/film/Draw.tsx draws the circle round the planet.

/** Away from its place on the film: to the side, up, and how large by what it is there. */
export type Shift = readonly [x: number, y: number, k: number];
export const HERE: Shift = [0, 0, 1];

const smooth = (a: number, b: number, x: number) => {
  const k = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return k * k * (3 - 2 * k);
};

/** On the film (worlds.ts: sea, desert). `r`: of the moon, its disc; of the planet, how far its rings go to the sides, `ball` itself. */
export const MOON = { x: 0.6, y: 0.27, r: 0.098 };
export const PLANET = { x: 0.16, y: 0.155, r: 0.447, ball: 0.205 };

/** `wide`: the window's width by its height. In a narrow one the moon comes in, and up over the name, a little smaller. */
export function moonShift(wide: number): Shift {
  const narrow = smooth(1.35, 0.95, wide);
  const k = 1 - 0.2 * narrow - 0.16 * smooth(0.9, 0.5, wide);
  const x = Math.min(MOON.x, wide / 2 - MOON.r * k - 0.035 - 0.017 * smooth(0.8, 1.2, wide));
  return [x - MOON.x, 0.1 * narrow, k];
}

/** The planet comes to the middle, and is as large as lets its rings be whole. */
export function planetShift(wide: number): Shift {
  const half = Math.min(wide, 16 / 9) / 2 - 0.012;
  const k = Math.min(1 - 0.2 * smooth(1.2, 0.85, wide), half / PLANET.r);
  // (Flatter than the film, the frame goes over the window's top: lower, then.)
  const top = 0.5 / Math.max(1, wide / (16 / 9)) - 0.03;
  return [Math.min(PLANET.x, half - PLANET.r * k) - PLANET.x, Math.min(-0.045 * smooth(1.2, 0.8, wide), top - PLANET.ball - PLANET.y), k];
}
