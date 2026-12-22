// The rows the timeline shows now: the tracks, the row size and the open groups. The size is kept for every project, the
// open groups for each project (kept.ts); a height being dragged lives only here until it is let go.
import { useCallback, useMemo, useState } from 'react'
import type { Track } from '@ovs/project'
import { readKept, writeKept } from '../kept'
import { buildRows, ROW_SIZES, type Row, type RowSize } from './rows'

const SIZE_KEY = 'ovs.timeline.rowSize'
const OPEN_KEY = 'ovs.timeline.openGroups'
/** The most the shell keeps under one key (apps/desktop uiPrefs.ts): the projects changed longest ago are forgotten. */
const KEPT_CHARS = 4096

const keptSize = (): RowSize => {
  const v = readKept(SIZE_KEY) as RowSize | null
  return v && ROW_SIZES.includes(v) ? v : 'm'
}

function keepOpen(groups: ReadonlyMap<string, string[]>): void {
  const list = [...groups]
  let text = JSON.stringify(list)
  while (text.length > KEPT_CHARS && list.length) {
    list.shift()
    text = JSON.stringify(list)
  }
  writeKept(OPEN_KEY, text)
}

/** [project id, its open groups], the one changed last at the end. */
function keptOpen(): [string, string[]][] {
  try {
    const v: unknown = JSON.parse(readKept(OPEN_KEY) || '[]')
    return Array.isArray(v) ? v.filter((e): e is [string, string[]] => Array.isArray(e) && typeof e[0] === 'string' && Array.isArray(e[1])) : []
  } catch {
    return []
  }
}

export interface Rows {
  rows: Row[]
  size: RowSize
  setSize(size: RowSize): void
  /** Opens or closes a group. */
  setOpen(group: string, open: boolean): void
  /** A track's height while its edge is dragged; null when it is let go. */
  setDragHeight(drag: { track: number; height: number } | null): void
}

export function useRows(tracks: readonly Track[], project: string): Rows {
  const [size, putSize] = useState(keptSize)
  const [groups, putGroups] = useState(() => new Map(keptOpen()))
  const [drag, setDragHeight] = useState<{ track: number; height: number } | null>(null)
  const setSize = useCallback((next: RowSize) => {
    putSize(next)
    writeKept(SIZE_KEY, next)
  }, [])
  const setOpen = useCallback(
    (group: string, open: boolean) =>
      putGroups((was) => {
        const now = new Set(was.get(project))
        if (open) now.add(group)
        else now.delete(group)
        const next = new Map(was)
        next.delete(project)
        if (now.size) next.set(project, [...now])
        keepOpen(next)
        return next
      }),
    [project],
  )
  const open = useMemo(() => new Set(groups.get(project)), [groups, project])
  const rows = useMemo(() => buildRows(tracks, { open, size, ...(drag ? { drag } : {}) }), [tracks, open, size, drag])
  return { rows, size, setSize, setOpen, setDragHeight }
}
