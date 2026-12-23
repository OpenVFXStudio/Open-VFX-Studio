/** The timeline has the keys again: after a name was given, or when Escape leaves a panel. */
export const focusTimeline = (): void => document.querySelector<HTMLElement>('[data-testid="timeline"]')?.focus({ preventScroll: true })
