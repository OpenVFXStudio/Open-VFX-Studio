// An agent asked to install a model OVS has not verified (spec: 2026-12-07-model-store-design.md), or an npm package
// outside OVS's checked set for the project's scenes (spec: 2026-12-08-motion-graphics-2-design.md). Agents cannot
// install those themselves: the request waits here, a card in the notices at the top, for the user's
// yes or no. Approving also allows a model's own code, so the notice says when it has some.
import { api } from '../api'
import { plainError, storeRefusal } from '../errors'
import { fetchText, sizeText } from '../downloadSize'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { useStudio, type ModelApproval } from '../store'
import { actorName } from './HistoryPanel'
import { LicenceBadge } from '../ui/LicenceBadge'
import { AddonPreview } from './AddonStore'
import { Leave } from '../ui/Leave'
import { NoticeCard } from '../ui/NoticeCard'
import { openLibrary } from '../workspace/state'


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
      if (approve) openLibrary('jobs')
    } catch (e) {
      // A model refused on the yes (changed, installed meanwhile, no longer runs here): said in the user's language.
      s.showToast(storeRefusal(e, m, !!a.version) ?? plainError(e, m))
    }
  }

  /** Agents install without asking from now on (Settings › Models), what waits here too. */
  const always = async () => {
    try {
      await api.put('/api/settings', { installWithoutAsking: true })
    } catch (e) {
      return useStudio.getState().showToast(plainError(e, m))
    }
    for (const a of list) await answer(a, true)
  }

  const buttons = (a: ModelApproval, yes: string, no: string) => (
    <>
      <button type="button" className="primary" onClick={() => void answer(a, true)}>
        {yes}
      </button>
      <button type="button" onClick={() => void answer(a, false)}>
        {no}
      </button>
      <button type="button" title={m.modelSettings.installWithoutAsking} onClick={() => void always()}>
        {m.approvals.always}
      </button>
    </>
  )

  // Each request is a card of its own in the stack (one line; what it downloads, its licence and its code under Show
  // more).
  return (
    <Leave>
      <div className="notice-group">
        {list.map((a) => {
          const who = actorName({ kind: 'agent', name: a.client }, m)
          const req = a.kind === 'agentModel' || a.kind === 'agentFamily' ? a.agent : undefined
          if (req) {
            // A model or family the agent made: everything it downloads, its licence and the code, before anything
            // runs. A family's code runs inside the OVS engine (not in an environment of its own): the notice says so.
            return (
              <NoticeCard
                key={a.id}
                label={m.approvals.region}
                tone="ask"
                className="approval-agent"
                text={
                  <>
                    {m.approvals.made(who, req.name, fetchText(req.totalGb, req.more))}{' '}
                    {a.kind === 'agentFamily' ? m.approvals.familyCode : m.approvals.agentCode(who)}
                  </>
                }
                actions={buttons(a, m.approvals.allow, m.approvals.dontAllow)}
              >
                <div className="approval-agent-text">
                  <span className="muted">{m.approvals.licence(req.license, req.commercial)}</span>
                  <details>
                    <summary>{m.approvals.downloads(req.files.length, fetchText(req.totalGb, req.more))}</summary>
                    <ul>
                      {req.files.map((f) => (
                        <li key={`${f.repo}/${f.path}`}>
                          {f.repo}/{f.path} · {m.approvals.fileSize(f.gb)}
                        </li>
                      ))}
                      {(req.envGb ?? 0) > 0 && <li>{m.approvals.pytorch(sizeText(req.envGb ?? 0))}</li>}
                    </ul>
                    {req.packages.length > 0 && <p>{m.approvals.packages(formats().list(req.packages))}</p>}
                  </details>
                  <details>
                    <summary>{m.approvals.showCode}</summary>
                    <pre className="scroll-area">{req.adapter}</pre>
                  </details>
                </div>
              </NoticeCard>
            )
          }
          const ask = a.kind === 'addon' ? a.addon : undefined
          if (ask) {
            // An add-on the agent found: what it is, its picture and licence, how big and where from, before anything
            // downloads. The yes is the user's.
            const kind = m.addons.kinds[ask.kind] ?? ask.kind
            return (
              <NoticeCard
                key={a.id}
                label={m.approvals.region}
                tone="ask"
                className="approval-addon"
                text={m.addons.asks(who, kind, ask.name, m.addons.size(ask.bytes))}
                actions={buttons(a, m.approvals.install, m.approvals.decline)}
              >
                <div className="approval-addon-detail">
                  <AddonPreview route={ask.preview} name={ask.name} />
                  <div className="approval-agent-text">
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
                </div>
              </NoticeCard>
            )
          }
          if (a.kind === 'scenePackage') {
            return (
              <NoticeCard
                key={a.id}
                label={m.approvals.region}
                tone="ask"
                text={[
                  m.approvals.scenePackage(who, a.name),
                  a.package?.publisher && m.approvals.packageBy(a.package.publisher),
                  a.package && m.approvals.packagesAlong(a.package.along),
                  m.approvals.packageCode,
                ].filter(Boolean).join(' ')}
                actions={buttons(a, m.approvals.install, m.approvals.decline)}
              />
            )
          }
          return (
            <NoticeCard
              key={a.id}
              label={m.approvals.region}
              tone="ask"
              text={
                <>
                  {(a.kind === 'untried' ? m.collection.agentAsks : m.approvals.asks)(who, a.name, fetchText(a.sizeGb, a.more))}
                  {a.version && ` ${m.approvals.version(a.kind === 'untried' ? a.version : a.version.toUpperCase())}`}
                  {a.remoteCode && ` ${m.approvals.runsCode}`}
                </>
              }
              actions={buttons(a, m.approvals.install, m.approvals.decline)}
            />
          )
        })}
      </div>
    </Leave>
  )
}
