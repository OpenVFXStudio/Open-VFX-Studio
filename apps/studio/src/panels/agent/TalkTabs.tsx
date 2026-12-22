// The two places to talk to an agent (spec: 2026-12-22-agent-window-design.md): in OVS, or in the agent's own app. The
// dot says who is on the project now: amber while one works, emerald when it is ready.
import { useRef, type KeyboardEvent } from 'react'
import { inOwnApp, ownAppRuns, type Talk } from '../../agents'
import { useT } from '../../i18n'
import { useStudio } from '../../store'

type Dot = 'working' | 'ready' | null

function useDots(): Record<Talk, Dot> {
  const chat = useStudio((s) => s.chat.status.state)
  const connected = useStudio((s) => s.agents.some(inOwnApp))
  const working = chat === 'working' || chat === 'starting'
  const outside = useStudio((s) => ownAppRuns(s.agentWork, working).length > 0)
  return {
    here: working ? 'working' : chat === 'ready' ? 'ready' : null,
    ownApp: outside ? 'working' : connected ? 'ready' : null,
  }
}

export const panelId = 'agent-talk-panel'
const tabId = (t: Talk) => `agent-talk-${t}`

export function TalkTabs({ talk, onChange }: { talk: Talk | null; onChange: (t: Talk) => void }) {
  const m = useT().agentWindow
  const dots = useDots()
  const row = useRef<HTMLDivElement>(null)
  const onKey = (e: KeyboardEvent) => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return
    e.preventDefault()
    const to: Talk = e.key === 'Home' ? 'here' : e.key === 'End' ? 'ownApp' : talk === 'here' ? 'ownApp' : 'here'
    onChange(to)
    row.current?.querySelector<HTMLElement>(`#${tabId(to)}`)?.focus()
  }
  return (
    <div ref={row} role="tablist" aria-label={m.where} className="talk-tabs" onKeyDown={onKey}>
      {(['here', 'ownApp'] as const).map((t) => (
        <button
          key={t}
          id={tabId(t)}
          type="button"
          role="tab"
          aria-selected={talk === t}
          aria-controls={panelId}
          tabIndex={talk === t || (!talk && t === 'here') ? 0 : -1}
          onClick={() => onChange(t)}
        >
          <span>{m.tabs[t]}</span>
          {dots[t] && (
            <>
              <span data-testid={`dot-${t}`} className={`talk-dot is-${dots[t]}`} aria-hidden="true" />
              <span className="sr-only">{m.dot[dots[t]]}</span>
            </>
          )}
        </button>
      ))}
    </div>
  )
}
