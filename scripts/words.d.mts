export type Texts = Record<string, string>
export function flatten(words: unknown, at?: string): Texts
export function hash(text: string): string
export function texts(words: { studio: unknown; shell: unknown; page: unknown }): Texts
export function stale(english: Texts, made: Texts): string[]
export function madeFrom(id: string): Texts
export function page(id: string): unknown
