// An agent asked to install a model OVS has not verified (spec: 2026-12-07-model-store-design.md), or an npm package
// outside OVS's checked set for the project's scenes (spec: 2026-12-08-motion-graphics-2-design.md). Agents cannot
// install those themselves: the request waits here, under the title bar like the recovery notice, for the user's
// yes or no. Approving also allows a model's own code, so the notice says when it has some.
import { api, ApiError } from '../api'
import { useT } from '../i18n'
import { useStudio, type ModelApproval } from '../store'
import { actorName } from './HistoryPanel'
import { LicenceBadge } from '../ui/LicenceBadge'
import { AddonPreview } from './AddonStore'
import { storeRefusal } from './ModelStore'
import { Leave } from '../ui/Leave'

const size = (gb: number) => (gb < 10 ? gb.toFixed(1) : Math.round(gb).toString())

export function ModelApprovals() {
  const list = useStudio((s) => s.modelApprovals)
  const m = useT()
  if (!list.length) return <Leave>{null}</Leave>

  const answer = async (a: ModelApproval, approve: boolean) => {
    const s = useStudio.getState()
    try {
      await api.post(`/api/models/approvals/${encodeURIComponent(a.id)}`, { approve })
      // The core's model_approvals event refreshes the list; drop it here too so the answer shows at once.
      useStudio.setState({ modelApprovals: useStudio.getState().modelApprovals.filter((x) => x.id !== a.id) })
      if (approve) useStudio.getState().setTab('jobs')
    } catch (e) {
      // A model refused on the yes (changed, installed meanwhile, no longer runs here): said in the user's language.
      s.showToast(storeRefusal(e, m, !!a.version) ?? (e instanceof ApiError ? e.error.message : e instanceof Error ? e.message : String(e)))
    }
  }

  return (
    <Leave>
      <section role="region" aria-label={m.approvals.region} className="recovery ask">
        <ul>
          {list.map((a) => {
            const who = actorName({ kind: 'agent', name: a.client }, m)
            const req = a.kind === 'agentModel' || a.kind === 'agentFamily' ? a.agent : undefined
            if (req) {
              // A model or family the agent made: everything it downloads, its licence and the code, before anything
              // runs. A family's code runs inside the OVS engine (not in an environment of its own): the notice says so.
              return (
                <li key={a.id} className="approval-agent">
                  <div className="approval-agent-text">
                    <span>
                      {m.approvals.made(who, req.name, size(req.totalGb))}{' '}
                      {a.kind === 'agentFamily' ? m.approvals.familyCode : m.approvals.agentCode(who)}
                    </span>
                    <span className="muted">{m.approvals.licence(req.license, req.commercial)}</span>
                    <details>
                      <summary>{m.approvals.downloads(req.files.length, size(req.totalGb))}</summary>
                      <ul>
                        {req.files.map((f) => (
                          <li key={`${f.repo}/${f.path}`}>
                            {f.repo}/{f.path} · {m.approvals.fileSize(f.gb)}
                          </li>
                        ))}
                        {(req.envGb ?? 0) > 0 && <li>{m.approvals.pytorch(m.approvals.fileSize(req.envGb ?? 0))}</li>}
                      </ul>
                      {req.packages.length > 0 && <p>{m.approvals.packages(req.packages.join(', '))}</p>}
                    </details>
                    <details>
                      <summary>{m.approvals.showCode}</summary>
                      <pre className="scroll-area">{req.adapter}</pre>
                    </details>
                  </div>
                  <button type="button" className="primary" onClick={() => void answer(a, true)}>
                    {m.approvals.allow}
                  </button>
                  <button type="button" onClick={() => void answer(a, false)}>
                    {m.approvals.dontAllow}
                  </button>
                </li>
              )
            }
            const ask = a.kind === 'addon' ? a.addon : undefined
            if (ask) {
              // An add-on the agent found: what it is, its picture and licence, how big and where from, before anything
              // downloads. The yes is the user's.
              const kind = m.addons.kinds[ask.kind] ?? ask.kind
              return (
                <li key={a.id} className="approval-addon">
                  <AddonPreview route={ask.preview} name={ask.name} />
                  <div className="approval-agent-text">
                    <span>{m.addons.asks(who, kind, ask.name, m.addons.size(ask.bytes))}</span>
                    <span className="approval-addon-facts">
                      <LicenceBadge label={ask.label} />
                      <span className="muted">{ask.licenceName || ask.licence}</span>
                      {ask.adult && <span className="store-code">{m.addons.adult}</span>}
                      {ask.gated && <span className="store-code">{m.addons.gated}</span>}
                      {!ask.verified && <span className="muted">{m.addons.notVerified}</span>}
                      {ask.page && (
                        <a href={ask.page} target="_blank" rel="noopener noreferrer">
                          {m.addons.source}
                        </a>
                      )}
                    </span>
                    {ask.files.length > 0 && <span className="muted approval-addon-files">{m.addons.files(ask.files)}</span>}
                  </div>
                  <button type="button" className="primary" onClick={() => void answer(a, true)}>
                    {m.approvals.install}
                  </button>
                  <button type="button" onClick={() => void answer(a, false)}>
                    {m.approvals.decline}
                  </button>
                </li>
              )
            }
            if (a.kind === 'scenePackage') {
              return (
                <li key={a.id}>
                  <span>
                    {m.approvals.scenePackage(who, a.name)} {m.approvals.packageCode}
                  </span>
                  <button type="button" className="primary" onClick={() => void answer(a, true)}>
                    {m.approvals.install}
                  </button>
                  <button type="button" onClick={() => void answer(a, false)}>
                    {m.approvals.decline}
                  </button>
                </li>
              )
            }
            return (
              <li key={a.id}>
                <span>
                  {m.approvals.asks(who, a.name, size(a.sizeGb))}
                  {a.version && ` ${m.approvals.version(a.version.toUpperCase())}`}
                  {a.remoteCode && ` ${m.approvals.runsCode}`}
                </span>
                <button type="button" className="primary" onClick={() => void answer(a, true)}>
                  {m.approvals.install}
                </button>
                <button type="button" onClick={() => void answer(a, false)}>
                  {m.approvals.decline}
                </button>
              </li>
            )
          })}
        </ul>
      </section>
    </Leave>
  )
}
