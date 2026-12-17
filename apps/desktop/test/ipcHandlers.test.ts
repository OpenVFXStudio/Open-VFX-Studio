// Every channel the preload invokes or sends has a handler in the main process, so a missing one cannot ship again
// (the Jobs panel's "Show in folder" did nothing for releases because REVEAL_CHANNEL had none).
import { readdirSync, readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'

const src = path.join(__dirname, '..', 'src')
const read = (f: string) => readFileSync(path.join(src, f), 'utf8')

describe('ipc handlers', () => {
  it('has a handler in the main process for every channel the preload uses', () => {
    const used = new Set([...read('preload.ts').matchAll(/ipcRenderer\.(?:invoke|send|sendSync)\(\s*([A-Z_]+)/g)].map((m) => m[1]!))
    expect(used.size).toBeGreaterThan(10)
    const mainSide = readdirSync(src)
      .filter((f) => f.endsWith('.ts') && !f.toLowerCase().includes('preload'))
      .map(read)
      .join('\n')
    const handled = new Set([...mainSide.matchAll(/(?:ipcMain\.(?:handle|on)|\bhandle(?:<[^>]*>)?)\(\s*([A-Z_]+)/g)].map((m) => m[1]!))
    expect([...used].filter((c) => !handled.has(c))).toEqual([])
  })
})
