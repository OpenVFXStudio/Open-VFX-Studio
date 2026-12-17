// scripts/updater-e2e/run.mjs leaves no test install behind on any way out: an install left registered could later be
// uninstalled without the run's temp OVS_HOME. (The script itself is run by hand on Windows; this reads its source.)
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'

const run = readFileSync(path.join(__dirname, 'run.mjs'), 'utf8')

describe('the update checks clean up on every way out', () => {
  it('uninstalls with the temp OVS_HOME', () => {
    expect(run).toMatch(/function cleanUp\(\) \{[\s\S]*?spawnSync\(path\.join\(dir, un\), \[`\/S _\?=\$\{dir\}`\], \{ windowsVerbatimArguments: true, env \}\)/)
    expect(run).toMatch(/const env = \{ \.\.\.process\.env, OVS_HOME: home,/)
  })

  it('on Ctrl+C and termination', () => {
    for (const signal of ['SIGINT', 'SIGTERM']) expect(run).toContain(`'${signal}'`)
    expect(run).toMatch(/process\.on\(signal, \(\) => \{[\s\S]*?cleanUp\(\)\s*\r?\n\s*process\.exit\(130\)/)
  })

  it('when the guard on the real ~/.ovs stops the run', () => {
    expect(run).toMatch(/const watch = setInterval\(\(\) => \{[\s\S]*?cleanUp\(\)\s*\r?\n\s*process\.exit\(3\)/)
  })

  it('at the end, unless --keep (which says what it left)', () => {
    expect(run).toMatch(/\} finally \{[\s\S]*?if \(flags\.has\('--keep'\)\) \{[\s\S]*?kept:[\s\S]*?\} else \{\s*\r?\n\s*cleanUp\(\)/)
  })

  it('every other exit is the usage message, before anything is installed', () => {
    const exits = [...run.matchAll(/process\.exit\((\d+|failed \? 1 : 0)\)/g)].map((m) => m[1])
    expect(exits.sort()).toEqual(['130', '2', '3', 'failed ? 1 : 0'].sort())
  })
})
