// How the language shown now writes numbers, sizes, dates and lists (intl.ts). Call it at the moment it is needed, never at
// module load; a component with `useT()` is drawn again when the language changes.
import { useStudio } from '../store'
import { formatsOf, type Formats } from './intl'

export { formatsOf, letters, typedNumber } from './intl'
export const formats = (): Formats => formatsOf(useStudio.getState().lang)
