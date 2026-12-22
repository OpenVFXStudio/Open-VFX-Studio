// Opens the inspector, and one of its sections, from anywhere (a clip's menu on the timeline): the inspector listens to
// open at the section's tab (workspace/Inspector.tsx), its rows to unfold the section and bring it into sight
// (PropertiesPanel.tsx).
export const SHOW_PROPERTIES = 'ovs:show-properties'
let wanted: string | null = null
export const showProperties = (section?: string): void => {
  wanted = section ?? null
  window.dispatchEvent(new CustomEvent(SHOW_PROPERTIES, { detail: section ?? null }))
}
/** The section asked for last, once: the rows may only be made after the card has opened. */
export const takeWantedSection = (): string | null => {
  const w = wanted
  wanted = null
  return w
}
