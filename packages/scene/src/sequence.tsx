// Sequencing: Series (back to back), Loop, stagger. The pure helpers serve HTML scenes too.
import { Children, isValidElement, type ReactElement, type ReactNode } from 'react'
import { Sequence, useFrame } from './context'

export { seriesAt, loopFrame, stagger, staggerProgress } from './timing'
import { loopFrame } from './timing'

interface SeriesItemProps {
  durationInFrames: number
  children?: ReactNode
}

function SeriesSequence({ children }: SeriesItemProps) {
  return <>{children}</>
}

function SeriesImpl({ children }: { children?: ReactNode }) {
  let from = 0
  const items = Children.toArray(children).filter(isValidElement) as ReactElement<SeriesItemProps>[]
  return (
    <>
      {items.map((el, i) => {
        const node = (
          <Sequence key={i} from={from} durationInFrames={el.props.durationInFrames}>
            {el.props.children}
          </Sequence>
        )
        from += el.props.durationInFrames
        return node
      })}
    </>
  )
}

/** Children (<Series.Sequence durationInFrames>) play one after another. */
export const Series = Object.assign(SeriesImpl, { Sequence: SeriesSequence })

/** Repeats its children every `durationInFrames` frames (`times` loops, or forever). */
export function Loop({ durationInFrames, times, children }: { durationInFrames: number; times?: number; children?: ReactNode }) {
  const frame = useFrame()
  const local = loopFrame(frame, durationInFrames, times)
  if (local === null) return null
  return <Sequence from={frame - local}>{children}</Sequence>
}
