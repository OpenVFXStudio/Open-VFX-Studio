// The context menu of a picture or video (a Media item, a timeline clip): its recipe card's actions (stage 3a,
// Decision 5). Greyed with the reason when it has no card.
import type { Asset } from '@ovs/project'
import { useT } from '../i18n'
import { assetName } from '../media'
import { recipeMenu } from '../recipes'
import { ContextMenu, type MenuAt } from '../ui/ContextMenu'

export function AssetMenu({ asset, at, onClose }: { asset: Asset; at: MenuAt; onClose: () => void }) {
  const m = useT()
  const { items, why } = recipeMenu(asset, m)
  return <ContextMenu at={at} label={m.recipe.menu(assetName(asset))} items={items.map((i) => ({ ...i, disabled: why !== null }))} note={why} onClose={onClose} />
}
