import { useEffect, useState } from 'react'
import { isNarrow } from './state'

/** Whether the window is too narrow for the library beside its rail, as it is resized. */
export function useNarrow(): boolean {
  const [narrow, setNarrow] = useState(isNarrow)
  useEffect(() => {
    const look = () => setNarrow(isNarrow())
    look()
    window.addEventListener('resize', look)
    return () => window.removeEventListener('resize', look)
  }, [])
  return narrow
}
