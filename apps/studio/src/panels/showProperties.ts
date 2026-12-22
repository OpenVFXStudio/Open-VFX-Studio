// Opens the Properties card, and one of its sections, from anywhere (a clip's menu on the timeline): the card listens to
// unfold itself (Layout.tsx), its rows to unfold the section and bring it into sight (PropertiesPanel.tsx).
export const SHOW_PROPERTIES = 'ovs:show-properties'
let wanted: string | null = null
export const showProperties = (section?: string): void => {
  wanted = section ?? null
  window.dispatchEvent(new Event(SHOW_PROPERTIES))
}
/** The section asked for last, once: the rows may only be made after the card has opened. */
export const takeWantedSection = (): string | null => {
  const w = wanted
  wanted = null
  return w
}
