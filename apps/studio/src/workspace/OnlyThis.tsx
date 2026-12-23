// Said in a section whose settings go on the one clip shown, while others are chosen that could have them too.
import { useT } from '../i18n'
import { useChosen, type Chosen } from './together'

export function OnlyThis({ of }: { of: keyof Pick<Chosen, 'picture' | 'looks' | 'sound'> }) {
  const m = useT()
  return useChosen().filter((c) => c[of]).length > 1 ? <p className="only-this">{m.workspace.onlyThis}</p> : null
}
