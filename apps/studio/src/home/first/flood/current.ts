// @ts-nocheck From our website's first screen (lib/film/flood/current.ts, checked and tested there with three's types, which OVS does not carry).
// How the water goes at a point of the deep: its own slow swell, the whale that goes by in it, the hand that is drawn through
// it. Whatever floats asks here: bubbles, letters, the film.
import type { Hand } from '../swing';
import { clamp, type Vec } from './sums';

/** The whale, for what floats: some points along it (from the head back), its flukes, how those go and beat; 0 to 1 how much it is here. */
export interface Wake {
  spine: Float32Array;
  tail: Vec;
  go: number;
  beat: number;
  near: number;
  /** Its flukes sweep the picture: 0 to 1. */
  sweep: number;
}
/** Every so many joints of its spine are asked. */
const EVERY = 9;

export class Current {
  hand: Hand | null = null;
  wake: Wake | null = null;

  /** Into `out`, units a second, at the moment t of the sea's life. */
  at(x: number, y: number, z: number, t: number, out: Vec) {
    out[0] = 0.24 * Math.sin(y * 0.55 + t * 0.52) + 0.12 * Math.sin(x * 0.7 - t * 0.83 + 1);
    out[1] = 0.15 * Math.sin(x * 0.62 + t * 0.61) + 0.07 * Math.cos(z * 1.1 + t * 0.9);
    out[2] = 0.18 * Math.sin(x * 0.5 + y * 0.4 + t * 0.47);
    const { wake, hand } = this;
    if (wake && wake.near > 0.01) this.behind(wake, x, y, z, out);
    if (!hand) return out;
    const [dx, dy] = [x - hand.x, y - hand.y];
    const r = (dx * dx + dy * dy) * 0.9;
    if (r > 6) return out;
    const g = Math.exp(-r) * 0.5;
    out[0] += clamp(hand.vx, -9, 9) * g;
    out[1] += clamp(hand.vy, -9, 9) * g;
    return out;
  }

  /** It goes by: ahead of it the water gives way, along it is dragged with it, behind the flukes it rolls. */
  private behind({ spine, tail, go, beat, near, sweep }: Wake, x: number, y: number, z: number, out: Vec) {
    for (let i = 2; i * 3 < spine.length; i += EVERY) {
      const o = i * 3;
      const dx = x - spine[o];
      const dy = y - spine[o + 1];
      const dz = z - spine[o + 2];
      const r = (dx * dx + dy * dy * 1.2) / 15 + dz * dz * 0.0065;
      if (r > 6) continue;
      const g = Math.exp(-r) * near;
      out[0] += go * 0.3 * g;
      out[1] += dy * 0.018 * g;
      out[2] += 0.22 * g * (i < 14 ? 1 : 0.2);
    }
    const dx = x - tail[0];
    const dy = y - tail[1];
    const dz = z - tail[2];
    const r = (dx * dx + dy * dy) / 26 + dz * dz * 0.005;
    if (r > 6) return;
    const g = Math.exp(-r) * near;
    out[0] += (go * (0.55 + 0.6 * sweep) - dy * beat * 0.16) * g;
    out[1] += (beat * 0.95 + dx * beat * 0.1 + dy * 0.3 * sweep) * g;
    out[2] += (0.8 * Math.abs(beat) + 2.2 * sweep) * g;
  }
}
