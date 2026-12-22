// The agent's own program was not started: it is not on this computer, could not be confirmed as its maker's, or is too
// old. OVS installs no agent, so the one step is the maker's own page.
import type { AgentProblem as Problem } from '../../chat'
import { useT } from '../../i18n'

export function AgentProblem({ problem, agent }: { problem: Problem; agent: string }) {
  const m = useT().agentWindow.problem
  const p = m[problem.kind]
  return (
    <section className="sign-in" aria-label={p.title(agent)}>
      <h2>{p.title(agent)}</h2>
      <p>{p.what}</p>
      {problem.path && <p className="refused-file">{problem.path}</p>}
      {/* The desktop shell sends http(s) links to the system browser. */}
      <button type="button" className="primary wide" title={m.page} onClick={() => window.open(problem.installUrl, '_blank', 'noopener,noreferrer')}>
        {problem.kind === 'tooOld' ? m.update : m.install}
      </button>
    </section>
  )
}
