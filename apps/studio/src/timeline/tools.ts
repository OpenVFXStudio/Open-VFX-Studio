// The timeline's tools and its three switches. The switches are kept across restarts; the tool is not: OVS always starts
// with Select.
import { readKept, writeKept } from '../kept'

export type Tool = 'select' | 'blade' | 'ripple' | 'slip'
/** `snapping`: edges catch cuts, markers and the playhead. `linking`: linked clips are chosen and edited together.
 *  `closeGaps`: deleting, trimming and moving leave no gaps. */
export type EditSwitch = 'snapping' | 'linking' | 'closeGaps'

const FIRST: Record<EditSwitch, boolean> = { snapping: true, linking: true, closeGaps: false }
const key = (s: EditSwitch) => `ovs.timeline.${s}`

export function keptSwitch(s: EditSwitch): boolean {
  const v = readKept(key(s))
  return v === '1' ? true : v === '0' ? false : FIRST[s]
}
export const keepSwitch = (s: EditSwitch, on: boolean): void => writeKept(key(s), on ? '1' : '0')
