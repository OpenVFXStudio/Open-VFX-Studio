// The chapter markers as the list one pastes into a YouTube description, and in one line what YouTube would not take. In a
// chapter's own window on the ruler and in Export. The list and the rules: @ovs/project chapters.ts.
import { useEffect, useState } from 'react'
import { chaptersOf, type Marker } from '@ovs/project'
import { useT } from '../i18n'
import { plainError } from '../errors'
import { useStudio } from '../store'

export function CopyChapters({ markers, fps, from, to }: { markers: readonly Marker[]; fps: number; from: number; to: number }) {
  const m = useT()
  const c = m.chapters
  const [copied, setCopied] = useState(false)
  const found = chaptersOf(markers, fps, from, to)
  const text = found?.text
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 2500)
    return () => clearTimeout(timer)
  }, [copied])
  useEffect(() => setCopied(false), [text])
  if (!found) return null
  const p = found.problem
  return (
    <div className="copy-chapters">
      <button type="button" onClick={() => void navigator.clipboard.writeText(found.text).then(() => setCopied(true), (e) => useStudio.getState().showToast(plainError(e, m)))}>
        {copied ? m.agentWindow.own.copied : c.copy}
      </button>
      {p && <p>{p.why === 'few' ? c.few : p.why === 'first' ? c.first : p.why === 'name' ? c.name(p.at) : c.short(p.at)}</p>}
    </div>
  )
}
