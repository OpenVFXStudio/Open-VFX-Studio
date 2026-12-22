// Whether the mixer is open: this window's own, kept across restarts. The one place that opens it.
import { create } from 'zustand'
import { readKept, writeKept } from '../kept'

const KEY = 'ovs.mixer'
export const useMixer = create<{ open: boolean }>(() => ({ open: readKept(KEY) === '1' }))
export function toggleMixer(): void {
  const open = !useMixer.getState().open
  useMixer.setState({ open })
  writeKept(KEY, open ? '1' : '')
}
