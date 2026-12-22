// A failure in a panel or a dialog: the sentence, and Details for the technical text where the sentence does not say
// what happened (errors.ts).
import { useState } from 'react'
import { technicalOf } from '../errors'
import { useT } from '../i18n'

export function Reason({ said }: { said: string }) {
  const m = useT()
  // The one whose Details are open: another one starts closed.
  const [opened, setOpened] = useState<string | null>(null)
  const technical = technicalOf(said)
  return (
    <>
      {said}
      {technical !== null &&
        (opened === said ? (
          <code className="technical">{technical}</code>
        ) : (
          <>
            {' '}
            <button type="button" className="link" onClick={() => setOpened(said)}>
              {m.errors.details}
            </button>
          </>
        ))}
    </>
  )
}
