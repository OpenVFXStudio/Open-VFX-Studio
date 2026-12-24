// The agent's own program was not started: it is not on this computer, could not be confirmed as its maker's, or is too
// old. OVS installs no agent, so the one step is the maker's own page; when another agent is on this computer, that one
// can be taken instead.
import type { AgentProblem as Problem } from '../../chat'
import { useT } from '../../i18n'

export function AgentProblem({ problem, agent, other }: { problem: Problem; agent: string; other?: { name: string; take(): void } | null }) {
  const m = useT().agentWindow.problem
  const p = m[problem.kind]
  return (
    <section className="sign-in" aria-label={p.title(agent)}>
      <h2>{p.title(agent)}</h2>
      {/* The one whose desktop app does not hold the program. */}
      <p>{problem.kind === 'missing' && problem.agent === 'antigravity' ? m.needsCli : p.what}</p>
      {problem.path && <p className="refused-file">{problem.path}</p>}
      {/* The desktop shell sends http(s) links to the system browser. */}
      <button type="button" className="primary wide" title={m.page} onClick={() => window.open(problem.installUrl, '_blank', 'noopener,noreferrer')}>
        {problem.kind === 'tooOld' ? m.update : m.install}
      </button>
      {other && (
        <button type="button" className="wide" onClick={other.take}>
          {m.takeOther(other.name)}
        </button>
      )}
    </section>
  )
}
