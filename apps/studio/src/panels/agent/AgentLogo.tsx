// An agent's mark in a row that names it. The official files, unmodified (Claude: anthropic.com/press-kit; OpenAI:
// openai.com/brand, for Codex, which has no mark of its own; Antigravity: antigravity.google/press), used only to say which product a row is about, like Hugging
// Face's in Settings. Any other agent gets a plain glyph of ours.
import antigravity from '../../logos/antigravity.svg'
import claude from '../../logos/claude.svg'
import openaiBlack from '../../logos/openai-black.svg'
import openaiWhite from '../../logos/openai-white.svg'
import { useStudio } from '../../store'

export function AgentLogo({ of }: { of: 'claude' | 'codex' | 'antigravity' | 'custom' | 'other' }) {
  const dark = useStudio((s) => s.resolvedTheme === 'dark')
  if (of === 'claude') return <img className="agent-logo" src={claude} alt="" draggable={false} />
  if (of === 'antigravity') return <img className="agent-logo" src={antigravity} alt="" draggable={false} />
  if (of === 'codex') return <img className="agent-logo is-wide" src={dark ? openaiWhite : openaiBlack} alt="" draggable={false} />
  return (
    <svg className="agent-logo" viewBox="0 0 24 24" aria-hidden="true">
      <rect x="3.5" y="4.5" width="17" height="15" rx="3" />
      <path d="M8 10l2.5 2.25L8 14.5M12.5 15h3.5" />
    </svg>
  )
}
