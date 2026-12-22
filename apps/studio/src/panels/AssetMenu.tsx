// The context menu of a picture or video (a Media item, a timeline clip): its recipe card's actions (stage 3a,
// Decision 5). Greyed with the reason when it has no card.
import type { Asset } from '@ovs/project'
import { useT } from '../i18n'
import { assetName } from '../media'
import { recipeMenu } from '../recipes'
import { ContextMenu, type MenuAt, type MenuItem } from '../ui/ContextMenu'

/** `first`: what else can be done with it, above the card's actions (the media library's own). */
export function AssetMenu({ asset, at, first = [], onClose }: { asset: Asset; at: MenuAt; first?: MenuItem[]; onClose: () => void }) {
  const m = useT()
  const { items, why } = recipeMenu(asset, m)
  return <ContextMenu at={at} label={m.recipe.menu(assetName(asset))} items={[...first, ...items.map((i, n) => ({ ...i, disabled: why !== null, separatorBefore: n === 0 && first.length > 0 }))]} note={why} onClose={onClose} />
}
