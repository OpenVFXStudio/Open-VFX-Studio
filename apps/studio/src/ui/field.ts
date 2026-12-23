/** Whether a key pressed here is a field's: one that is typed in, or a list. An open list has the focus on its option
 *  (styles.css draws it on the page: `appearance: base-select`), so the list is looked for around the target. */
export const inField = (target: EventTarget | null): boolean => target instanceof HTMLElement && (target.isContentEditable || target.closest('input, textarea, select') !== null)
