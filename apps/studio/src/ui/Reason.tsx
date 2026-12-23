// A failure in a panel or a dialog: the sentence, and Details for the technical text where the sentence does not say
// what happened (errors.ts).
import { useState } from 'react'
import { technicalOf } from '../errors'
import { useT } from '../i18n'

/** `technical`: a job's own error, where the caller has it (JobFailure.tsx: jobFailure); else what errors.ts kept. */
export function Reason({ said, technical = technicalOf(said) }: { said: string; technical?: string | null }) {
  const m = useT()
  // The one whose Details are open: another one starts closed.
  const [opened, setOpened] = useState<string | null>(null)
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
