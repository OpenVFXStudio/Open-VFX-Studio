// The side panel's Text tab: the text library and the caption list, one at a time.
import { useState } from 'react'
import { useT } from '../i18n'
import { CaptionsPanel } from './CaptionsPanel'
import { Choice } from './rows'
import { TextLibrary } from './TextLibrary'

type Part = 'captions' | 'texts'
let last: Part = 'captions'

export function WordsTab() {
  const w = useT().words
  const [part, setPart] = useState<Part>(last)
  return (
    <div className="words-tab">
      <Choice label={w.texts.which} value={part} options={[{ id: 'captions', name: w.captions }, { id: 'texts', name: w.texts.title }]} held={false} onChange={(p) => setPart((last = p))} />
      {part === 'captions' ? <CaptionsPanel /> : <TextLibrary />}
    </div>
  )
}
