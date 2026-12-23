// "Remove noise" of the Sound tab's Noise section: a model takes the noise out of what the selected clip plays (a job of
// the core, POST /api/noise), then the clip has an amount of it to turn. OVS brings no model: without one the tool says so.
import { toneOf } from '@ovs/project'
import { useState } from 'react'
import { api } from '../api'
import { plainError } from '../errors'
import { t as words, useT } from '../i18n'
import { formats } from '../i18n/format'
import { NeedsModelMark } from '../needs/NeedsModel'
import { askedForModel, openNeedsModel, useHasModel, type Need } from '../needs/state'
import { HUMAN, useStudio } from '../store'
import { OnlyThis } from '../workspace/OnlyThis'
import type { SoundClip } from './inspected'
import { cleaningOf, type NoiseStatus } from './noise'
import { patchSound, Row } from './SoundSections'

const toast = (e: unknown) => useStudio.getState().showToast(plainError(e, words()))
const need = (): Need => ({ tool: words().noise.remove, job: 'clean-sound' })

/** Cleans what `items` play and sets the tool on them; `again`: also what is cleaned already. */
export const removeNoise = (clip: SoundClip, items: string[], of: { amount?: number; oneVoice: boolean; again?: boolean }) =>
  api.post('/api/noise', { sequence: clip.sequence.id, items, ...of, actor: HUMAN }).catch((e) => askedForModel(e, need()) || toast(e))

export function RemoveNoise({ clip, status, held }: { clip: SoundClip; status: NoiseStatus | null; held: boolean }) {
  const m = useT()
  const has = useHasModel('clean-sound')
  const { clean, oneVoice } = toneOf(clip.item.sound) ?? {}
  // The choice stands here until its sound is on the clip: the clip goes on with what it has.
  const [picked, pick] = useState<boolean | null>(null)
  const one = picked ?? !!oneVoice
  const done = (v: boolean) => !!status && (v ? status.cleaned.oneVoice : status.cleaned.everyone)
  const job = useStudio((s) => cleaningOf(s.jobs, clip))
  const choice = !!status && (status.model?.oneVoice || status.cleaned.oneVoice)
  const on = !!clean && one === !!oneVoice
  const missing = !!status && !done(one)
  const takes = status?.seconds[one ? 'oneVoice' : 'everyone']
  const run = (again = false) => {
    if (missing && has === false) return openNeedsModel(need())
    void removeNoise(clip, [clip.item.id], { amount: clean || 1, oneVoice: one, ...(again ? { again } : {}) })
  }
  return (
    <div className="noise-tool">
      <OnlyThis of="sound" />
      {clean ? (
        <Row clip={clip} field="clean" label={m.noise.remove} held={held} />
      ) : (
        <span className="noise-name">
          {m.noise.remove}
          {missing && <NeedsModelMark need={need()} />}
        </span>
      )}
      <p className="snd-note">{on && missing && !job ? m.noise.notCleaned : m.noise.removeHint}</p>
      {choice && (
        <div role="radiogroup" aria-label={m.noise.keep} className="colour-tabs wide noise-keep">
          {[false, true].map((v) => (
            <label key={String(v)} className={one === v ? 'on' : ''}>
              <input
                type="radio"
                name="noise-keep"
                checked={one === v}
                disabled={held || !!job}
                onChange={() => {
                  if (clean && done(v)) {
                    pick(null)
                    patchSound(clip, { oneVoice: v || null })
                  } else pick(v)
                }}
              />
              <span>{v ? m.noise.mainVoice : m.noise.everyVoice}</span>
            </label>
          ))}
        </div>
      )}
      {job ? (
        <div className="noise-actions">
          <progress value={job.progress} max={1} aria-label={m.jobs.kinds['clean-sound'](job.subject ?? '')} />
          <span className="noise-far">{job.state === 'queued' ? m.jobs.step.waiting : formats().percent(job.progress * 100)}</span>
          <button type="button" className="snd-reset" onClick={() => void api.post(`/api/jobs/${encodeURIComponent(job.id)}/cancel`).catch(toast)}>
            {m.jobs.cancel}
          </button>
        </div>
      ) : (
        status &&
        (!on || missing || status.older) && (
          <div className="noise-actions">
            <button type="button" className="snd-reset" disabled={held} title={on && !missing ? m.noise.redoHint(status.model?.name ?? '') : undefined} onClick={() => run(on && !missing)}>
              {on && !missing ? m.noise.redo : m.noise.remove}
            </button>
            {missing && takes != null && <span className="noise-far">{m.jobs.about(takes)}</span>}
          </div>
        )
      )}
    </div>
  )
}
