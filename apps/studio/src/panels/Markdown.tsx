// The small part of Markdown agents write in replies and style documents: paragraphs, bullet and numbered lists,
// headings, **bold**, `code`, and web links. Built from React elements only, so text from the agent is never treated as
// HTML (a `<script>` in it is words on the page). Links are http and https only; the desktop app opens them in the
// system browser.
import type { ReactNode } from 'react'

/** A link that leaves the app (the desktop shell sends it to the system browser). */
function link(href: string, label: ReactNode, key: string): ReactNode {
  return (
    <a key={key} href={href} target="_blank" rel="noopener noreferrer">
      {label}
    </a>
  )
}

/** `**bold**`, `*set apart*`, `` `code` ``, `[label](https://…)` and bare `https://…` inside one line. A link to anywhere else (a file here:
 *  agents write `[a.html](file:///…)`) is its label alone: such an address opens nothing from the page. */
function inline(text: string, key: string): ReactNode[] {
  const out: ReactNode[] = []
  const re = /(\*\*[^*]+\*\*|(?<![\w*])\*(?=[^\s*])[^*]*[^\s*]\*(?![\w*])|`[^`]+`|\[[^\]]+\]\([^\s)]+\)|https?:\/\/[^\s<>"'`)\]]+)/g
  let last = 0
  let i = 0
  for (const m of text.matchAll(re)) {
    let t = m[0]
    const k = `${key}-${i++}`
    if (/^https?:\/\//.test(t)) {
      // A sentence's full stop or comma after an address is not part of it.
      t = t.replace(/[.,;:!?]+$/, '')
      if (m.index > last) out.push(text.slice(last, m.index))
      out.push(link(t, t, k))
      last = m.index + t.length
      continue
    }
    if (m.index > last) out.push(text.slice(last, m.index))
    if (t.startsWith('[')) {
      const at = t.indexOf('](')
      const [to, label] = [t.slice(at + 2, -1), inline(t.slice(1, at), k)]
      out.push(...(/^https?:\/\//.test(to) ? [link(to, label, k)] : label))
    } else if (t.startsWith('*') && !t.startsWith('**')) {
      out.push(<em key={k}>{inline(t.slice(1, -1), k)}</em>)
    } else {
      // Bold may hold code (`**name (`file`)**`), so its inside is formatted too.
      out.push(t.startsWith('**') ? <strong key={k}>{inline(t.slice(2, -2), k)}</strong> : <code key={k}>{t.slice(1, -1)}</code>)
    }
    last = m.index + t.length
  }
  if (last < text.length) out.push(text.slice(last))
  return out
}

type Block = { kind: 'p' | 'h'; lines: string[]; level?: number } | { kind: 'ul' | 'ol'; items: string[] }

function blocks(text: string): Block[] {
  const out: Block[] = []
  for (const raw of text.replace(/\r\n/g, '\n').split('\n')) {
    const line = raw.trimEnd()
    const bullet = /^\s*[-*•]\s+(.*)$/.exec(line)
    const numbered = /^\s*\d+[.)]\s+(.*)$/.exec(line)
    const heading = /^(#{1,6})\s+(.*)$/.exec(line)
    const prev = out.at(-1)
    if (!line.trim()) {
      out.push({ kind: 'p', lines: [] })
    } else if (bullet) {
      if (prev?.kind === 'ul') prev.items.push(bullet[1]!)
      else out.push({ kind: 'ul', items: [bullet[1]!] })
    } else if (numbered) {
      if (prev?.kind === 'ol') prev.items.push(numbered[1]!)
      else out.push({ kind: 'ol', items: [numbered[1]!] })
    } else if (heading) {
      out.push({ kind: 'h', lines: [heading[2]!], level: heading[1]!.length })
    } else if (prev?.kind === 'p') {
      prev.lines.push(line)
    } else {
      out.push({ kind: 'p', lines: [line] })
    }
  }
  return out.filter((b) => ('items' in b ? b.items.length : b.lines.length))
}

/** `headings`: headings are heading elements (a style's document: `# x` and `## x` are `<h2>`, deeper ones `<h3>`…), not
 *  the chat's bold lines. */
export function Markdown({ text, headings = false }: { text: string; headings?: boolean }) {
  return (
    <>
      {blocks(text).map((b, n) => {
        const k = `b${n}`
        if ('items' in b) {
          const items = b.items.map((it, j) => <li key={j}>{inline(it, `${k}-${j}`)}</li>)
          return b.kind === 'ul' ? <ul key={k}>{items}</ul> : <ol key={k}>{items}</ol>
        }
        const content = b.lines.flatMap((l, j) => (j ? [<br key={`${k}-br${j}`} />, ...inline(l, `${k}-${j}`)] : inline(l, `${k}-${j}`)))
        if (b.kind === 'h' && headings) {
          const H = `h${Math.min(6, Math.max(2, b.level ?? 2))}` as 'h2'
          return <H key={k}>{content}</H>
        }
        return b.kind === 'h' ? (
          <p key={k} className="md-h">
            {content}
          </p>
        ) : (
          <p key={k}>{content}</p>
        )
      })}
    </>
  )
}
