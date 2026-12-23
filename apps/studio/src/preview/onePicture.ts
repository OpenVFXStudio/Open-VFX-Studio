// The viewer is one place, and one thing at a time has it. A file from Media, a tool that waits for a press on the
// picture (a key's colour and the shapes, what a follow or a reframe is pointed at, Select) and a part a list plays each
// know only of themselves: here whichever is taken up puts the others away, so nothing waits unseen for a press.
import { setTool, useCut } from '../cut/state'
import { closeSource } from '../source/act'
import { useSource } from '../source/shown'
import { useStudio } from '../store'
import { useFollow } from '../track/follow'
import { useReframe } from '../track/reframe'
import { cancelPick } from '../vfx'
import { usePart } from './part'

const putDown = {
  cut: () => useCut.getState().tool && setTool(null),
  follow: () => useFollow.getState().pointing && useFollow.setState({ pointing: null }),
  reframe: () => useReframe.getState().pointing && useReframe.setState({ pointing: null }),
  select: () => useStudio.getState().vfxPick && void cancelPick(),
}
type Tool = keyof typeof putDown
function takenUp(tool: Tool): void {
  closeSource()
  for (const other of Object.keys(putDown) as Tool[]) if (other !== tool) putDown[other]()
}

useCut.subscribe((s, was) => s.tool && s.tool !== was.tool && takenUp('cut'))
useFollow.subscribe((s, was) => s.pointing && s.pointing !== was.pointing && takenUp('follow'))
useReframe.subscribe((s, was) => s.pointing && s.pointing !== was.pointing && takenUp('reframe'))
useStudio.subscribe((s, was) => s.vfxPick && !was.vfxPick && takenUp('select'))
// (A file is not shown over the other two: source/act.ts.)
useSource.subscribe((s, was) => {
  if (s.asset === null || s.asset === was.asset) return
  putDown.follow()
  putDown.reframe()
})
// The transport stands still while a file is there.
usePart.subscribe((s) => s.part && closeSource())
