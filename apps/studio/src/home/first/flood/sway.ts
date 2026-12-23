// @ts-nocheck From our website's first screen (lib/film/flood/sway.ts, checked and tested there with three's types, which OVS does not carry).
// What the water does to the letters of the name: it carries them along, rocks each in its own time, and before the eye that
// goes by the gap they bend aside. Speeds only; the springs that bring them home are swing.ts's.
import type { Body } from '../swing';
import type { Flow } from './air';
import type { Vec } from './sums';

const f: Vec = [0, 0, 0];

/** How much softer their springs are, and how much less is lost of a swing, when they are this deep in it (0 to 1). */
export const softness = (wet: number) => 1 - 0.86 * wet;
export const slowness = (wet: number) => 1 - 0.62 * wet;

/** `up`: how high the name's middle stands. `part`: how much room they make round `gap`, 0 to 1. */
export function sway(all: Body[], dt: number, t: number, wet: number, up: number, flow: Flow, part = 0, gap: readonly [number, number] = [0, 0]) {
  if (wet <= 0 || dt <= 0) return;
  const k = wet * dt;
  for (const { x, y, v, order } of all) {
    flow(x, y + up, 0, t, f);
    const o = order * 1.7;
    v[0] += (f[1] * 5.2 + 0.5 * Math.sin(t * 0.62 + o)) * k;
    v[1] += (f[0] * 6.5 + 1.1 * Math.sin(t * 0.47 + o * 1.3)) * k;
    v[2] += (0.55 * Math.sin(t * 0.53 + o * 0.7) - f[0] * 1.6) * k;
    v[3] += f[0] * 2.6 * k;
    v[4] += (f[1] * 2.6 + 0.55 * Math.sin(t * 0.71 + o * 0.9)) * k;
    v[5] += f[2] * 3.2 * k;
    if (part <= 0) continue;
    const [dx, dy] = [x - gap[0], y + up - gap[1]];
    const g = part * Math.exp(-(dx * dx) / 14 - (dy * dy) / 5) * dt;
    v[3] += Math.sign(dx) * 19 * g;
    v[1] += Math.sign(dx) * 8 * g;
  }
}

/** How far aside each stands where one picture stands for all of it. */
export const aside = (x: number, y: number, gap: readonly [number, number]) => 0.5 * Math.sign(x - gap[0]) * Math.exp(-((x - gap[0]) ** 2) / 14 - (y - gap[1]) ** 2 / 5);
