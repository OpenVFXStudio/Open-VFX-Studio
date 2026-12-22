// Over the media tiles: the search and the kinds (find.ts).
import { useT } from '../i18n'
import { MEDIA_KINDS, useMediaFind } from './find'

export function MediaFinder() {
  const m = useT()
  const { text, kind } = useMediaFind()
  return (
    <div className="media-finder">
      <input
        type="search"
        aria-label={m.media.search}
        placeholder={m.media.search}
        value={text}
        onChange={(e) => useMediaFind.setState({ text: e.target.value })}
        onKeyDown={(e) => {
          if (e.key !== 'Escape' || !text) return
          e.preventDefault()
          e.stopPropagation()
          useMediaFind.setState({ text: '' })
        }}
      />
      <div role="radiogroup" aria-label={m.media.show} className="find-kinds">
        {MEDIA_KINDS.map((k) => (
          <label key={k} className={k === kind ? 'on' : undefined}>
            <input type="radio" name="media-kind" checked={k === kind} onChange={() => useMediaFind.setState({ kind: k })} />
            {k === 'all' ? m.media.all : k === 'made' ? m.media.made : m.media.kind[k]}
          </label>
        ))}
      </div>
    </div>
  )
}
