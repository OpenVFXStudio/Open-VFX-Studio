// What this PC is using now (CPU, RAM, GPU, its memory): small meters in the title bar, midway between the project name and Render video, while a project is open
// (DESIGN.md §1), so a slow render or a full GPU explains itself. Read from GET /api/system/usage every 2 s while the
// window is in sight; nothing is read while it is hidden.
import { useEffect, useState } from 'react'
import { api } from '../api'
import { useT } from '../i18n'
import { formats } from '../i18n/format'

type Usage = {
  cpu: { percent: number }
  ram: { usedGb: number; totalGb: number }
  /** A Mac's GPU works in the RAM: it has no memory of its own to show. */
  gpu: { name: string; percent: number; vramUsedGb?: number; vramTotalGb?: number } | null
}

/** How often the meters are read. */
export const USAGE_EVERY_MS = 2000
/** At or above this share a meter turns amber: nearly full. */
const FULL = 90

const pct = (used: number, total: number) => (total > 0 ? Math.round((used / total) * 100) : 0)

function useUsage(): Usage | null {
  const [u, setU] = useState<Usage | null>(null)
  useEffect(() => {
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const read = async () => {
      clearTimeout(timer)
      if (document.visibilityState === 'hidden') return
      try {
        const v = await api.get<Usage>('/api/system/usage')
        if (live && v?.cpu && v?.ram) setU(v)
      } catch {
        /* an older core or a hiccup: the last reading stays */
      }
      if (live) timer = setTimeout(() => void read(), USAGE_EVERY_MS)
    }
    const onShow = () => {
      if (document.visibilityState === 'visible') void read()
    }
    void read()
    document.addEventListener('visibilitychange', onShow)
    return () => {
      live = false
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onShow)
    }
  }, [])
  return u
}

function Meter({ label, value, title }: { label: string; value: number; title: string }) {
  const v = Math.max(0, Math.min(100, Math.round(value)))
  return (
    <span role="meter" aria-label={label} aria-valuenow={v} aria-valuemin={0} aria-valuemax={100} title={title} className={`usage-meter${v >= FULL ? ' full' : ''}`}>
      <span className="usage-label" aria-hidden="true">
        {label}
      </span>
      <span className="usage-bar" aria-hidden="true">
        <span style={{ width: `${v}%` }} />
      </span>
      <span className="usage-num" aria-hidden="true">
        {formats().percent(v)}
      </span>
    </span>
  )
}

export function UsageMeters() {
  const m = useT().usage
  const u = useUsage()
  if (!u) return null
  return (
    <span className="usage-meters" role="group" aria-label={m.group}>
      {/* CPU, RAM, then the GPU and its memory (the user's order). */}
      <Meter label={m.cpu} value={u.cpu.percent} title={m.cpuBusy(Math.round(u.cpu.percent))} />
      <Meter label={m.ram} value={pct(u.ram.usedGb, u.ram.totalGb)} title={m.memory(m.ram, u.ram.usedGb, u.ram.totalGb)} />
      {u.gpu && <Meter label={m.gpu} value={u.gpu.percent} title={m.gpuBusy(u.gpu.name, Math.round(u.gpu.percent))} />}
      {u.gpu?.vramUsedGb !== undefined && u.gpu.vramTotalGb !== undefined && (
        <Meter label={m.vram} value={pct(u.gpu.vramUsedGb, u.gpu.vramTotalGb)} title={m.memory(m.vram, u.gpu.vramUsedGb, u.gpu.vramTotalGb)} />
      )}
    </span>
  )
}
