// The Generate tab's Add-ons block (plan 2c, Task 11; Decision 13): the LoRAs for the chosen family model, a row per
// LoRA with its strength. ControlNets and IP-Adapters are used through Guides (plan 2d, Decision 9: GenerateGuides.tsx).
// The core checks all of it again; this only keeps Generate shut until a row is whole.
import { useEffect, useState } from 'react'
import { api } from '../api'
import { useT } from '../i18n'
import { useFolderChanges } from '../modelsFolder'
import { useStudio, type Job } from '../store'
import { LicenceBadge, type Label, type LicenceUse } from '../ui/LicenceBadge'
import { fitsFamily, type AddonKind, type InstalledAddon, type Support } from './AddonStore'

/** One chosen LoRA, as the form holds it. */
/** A number field that is empty while the person types is `null`: it blocks Generate, it does not snap back. */
export type Row = { id: string; /** Its name when added, for a row whose add-on is gone. */ name?: string; strength: number | null }
/** What a run is sent: only what the kind uses (`POST /api/generate`, `addons`). */
export type AddonUse = { id: string; strength: number; image?: string; mode?: string; start?: number; end?: number }

export const MAX_LORAS = 5
export const DEFAULT: Record<AddonKind, number> = { lora: 1, controlnet: 0.8, ipadapter: 0.6 }
export const MAX: Record<AddonKind, number> = { lora: 2, controlnet: 2, ipadapter: 1 }
export const STEP = 0.05

export const newRow = (a: InstalledAddon): Row => ({ id: a.id, name: a.name, strength: DEFAULT[a.kind] })

/** The installed LoRAs this model's family can use (an add-on only listed as verified is not installed yet). */
export function fitting(all: InstalledAddon[], model: { family?: string; name: string; addons?: Support }): InstalledAddon[] {
  if (!model.addons) return []
  const f = { id: model.family ?? model.name, name: model.name, support: model.addons }
  return all.filter((a) => a.kind === 'lora' && a.installed !== false && !a.hidden && !a.blocked && fitsFamily(a, f))
}

/** Why a row cannot be sent yet (`null`: it can). */
export function rowProblem(r: Row, a: InstalledAddon | undefined): 'gone' | 'strength' | null {
  if (!a) return 'gone'
  if (r.strength === null || !(r.strength >= 0 && r.strength <= MAX[a.kind])) return 'strength'
  return null
}

export const body = (rows: Row[]): AddonUse[] => rows.map((r) => ({ id: r.id, strength: r.strength ?? 0 }))

/** Whether a typed range is whole: Start before End, both 0 to 1. */
export const rangeOk = (start: number | null, end: number | null) => start !== null && end !== null && start >= 0 && start < end && end <= 1

const RANK: Record<LicenceUse, number> = { nonCommercial: 0, check: 1, commercial: 2 }
/** The strictest of the labels: the lowest use; credit when any asks for it. */
export function strictest(labels: Label[]): Label {
  return labels.reduce<Label>((acc, l) => ({ use: RANK[l.use] < RANK[acc.use] ? l.use : acc.use, credit: acc.credit || l.credit }), { use: 'commercial', credit: false })
}
export const addonLabel = (a: InstalledAddon): Label => a.label ?? { use: 'check', credit: /^cc-by/i.test(a.licence ?? '') }

/** The installed add-ons, read again when an add-on install ends. A failed read keeps the last good list. */
export function useInstalledAddons(on: boolean): { list: InstalledAddon[]; failed: boolean; retry: () => void } {
  const [list, setList] = useState<InstalledAddon[]>([])
  const [failed, setFailed] = useState(false)
  const [tick, setTick] = useState(0)
  const ended = useStudio((s) => s.jobs.filter((j: Job) => j.kind === 'install-addon' && (j.state === 'done' || j.state === 'failed')).length) + useFolderChanges()
  useEffect(() => {
    if (!on) return
    let live = true
    api
      .get<InstalledAddon[]>('/api/addons')
      .then((r) => {
        if (!live) return
        setList(Array.isArray(r) ? r : [])
        setFailed(false)
      })
      .catch(() => live && setFailed(true))
    return () => {
      live = false
    }
  }, [on, ended, tick])
  return { list, failed, retry: () => setTick((n) => n + 1) }
}

export const num = (v: string): number | null => (v === '' || Number.isNaN(Number(v)) ? null : Number(v))

export function AddonsBlock({
  options, all, rows, onChange, onTrigger, failed, onRetry,
}: {
  options: InstalledAddon[]
  /** Every installed add-on, so a row can still name one that is no longer offered. */
  all: InstalledAddon[]
  failed?: boolean
  onRetry?: () => void
  rows: Row[]
  onChange: (rows: Row[]) => void
  onTrigger?: (word: string) => void
}) {
  const t = useT()
  const m = t.generate.addons
  const byId = (id: string) => options.find((a) => a.id === id)
  const kindName = (k: string) => (Object.hasOwn(t.addons.kinds, k) ? t.addons.kinds[k] : k)
  const full = rows.length >= MAX_LORAS
  const patch = (id: string, p: Partial<Row>) => onChange(rows.map((r) => (r.id === id ? { ...r, ...p } : r)))

  return (
    <section className="gen-addons" aria-labelledby="gen-addons-title">
      <h3 id="gen-addons-title" className="gen-label">
        {m.title}
      </h3>
      {failed && (
        <p className="gen-hint gen-addon-problem">
          {m.loadFailed}{' '}
          <button type="button" onClick={onRetry}>
            {t.addons.retry}
          </button>
        </p>
      )}
      {options.length === 0 && rows.length === 0 && !failed && <p className="gen-hint">{m.none}</p>}
      {rows.map((r) => {
        const a = byId(r.id)
        if (!a) {
          const was = all.find((x) => x.id === r.id)
          const name = was?.name ?? r.name ?? r.id
          return (
            <div key={r.id} role="group" aria-label={name} className="gen-addon">
              <div className="gen-addon-head">
                <span className="gen-addon-name">{name}</span>
                <button type="button" className="gen-addon-remove" aria-label={m.remove(name)} onClick={() => onChange(rows.filter((x) => x.id !== r.id))}>
                  ×
                </button>
              </div>
              <span className="gen-hint gen-addon-problem">{m.gone}</span>
            </div>
          )
        }
        const problem = rowProblem(r, a)
        return (
          <div key={r.id} role="group" aria-label={a.name ?? a.id} className="gen-addon">
            <div className="gen-addon-head">
              <span className="gen-addon-name">{a.name ?? a.id}</span>
              <span className="gen-addon-kind">{kindName(a.kind)}</span>
              <button type="button" className="gen-addon-remove" aria-label={m.remove(a.name ?? a.id)} onClick={() => onChange(rows.filter((x) => x.id !== r.id))}>
                ×
              </button>
            </div>
            <div className="gen-addon-strength">
              <input
                type="range"
                aria-label={m.strength}
                min={0}
                max={MAX[a.kind]}
                step={STEP}
                value={r.strength ?? ''}
                onChange={(e) => patch(r.id, { strength: num(e.target.value) })}
              />
              <input
                type="number"
                className="gen-addon-num"
                aria-label={`${m.strength} (number)`}
                min={0}
                max={MAX[a.kind]}
                step={STEP}
                value={r.strength ?? ''}
                onChange={(e) => patch(r.id, { strength: num(e.target.value) })}
              />
            </div>
            {problem && <span className="gen-hint gen-addon-problem">{m.badStrength(MAX[a.kind])}</span>}
            {onTrigger && (a.trigger?.length ?? 0) > 0 && (
              <div className="gen-addon-triggers" aria-label={m.triggers}>
                {a.trigger!.map((w) => (
                  <button key={w} type="button" className="gen-pill" onClick={() => onTrigger(w)}>
                    {w}
                  </button>
                ))}
              </div>
            )}
          </div>
        )
      })}
      {options.length > 0 && (
        <select
          className="gen-addon-add"
          aria-label={m.add}
          value=""
          onChange={(e) => {
            const a = byId(e.target.value)
            if (a) onChange([...rows, newRow(a)])
          }}
        >
          <option value="">{m.addPlaceholder}</option>
          {options.map((a) => (
            <option key={a.id} value={a.id} disabled={rows.some((r) => r.id === a.id) || full}>
              {a.name ?? a.id}
            </option>
          ))}
        </select>
      )}
    </section>
  )
}
