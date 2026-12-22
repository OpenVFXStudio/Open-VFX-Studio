// An agent begins to work while a value is half typed or half dragged: the field cannot keep it, and says so.
import { useEffect } from 'react'
import { useStudio } from '../store'

/** Once `held`, `drop` puts the value back; with something half made (`half`) the user is told. */
export function useDropWhenHeld(held: boolean, half: () => boolean, drop: () => void): void {
  useEffect(() => {
    if (!held) return
    if (half()) useStudio.getState().refusedNow()
    drop()
  }, [held])
}
