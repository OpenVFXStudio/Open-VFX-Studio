// The test build's installer additions (scripts/updater-e2e/build.mjs): the real installer.nsh, but its uninstall
// removes nothing from any OVS home. A left-over test install's uninstaller would otherwise clear the real ~/.ovs
// (runtime, engine, agents, tmp) when run without OVS_HOME.
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vitest'
// @ts-expect-error plain .mjs without types
import { testInclude } from './test-include.mjs'

const real = readFileSync(path.join(__dirname, '..', '..', 'apps', 'desktop', 'installer.nsh'), 'utf8')

describe("the test build's installer additions", () => {
  it('uninstall removes nothing from an OVS home', () => {
    const test: string = testInclude(real)
    const uninstall = /!macro customUnInstall\r?\n([\s\S]*?)!macroend/.exec(test)?.[1] ?? ''
    expect(uninstall).not.toMatch(/RMDir|Delete|OVS_HOME|\.ovs/)
    expect(test).not.toMatch(/RMDir \/r "\$R9\\(runtime|engine|agents|tmp|models)"/)
  })

  it('everything else is the real installer.nsh, unchanged', () => {
    const test: string = testInclude(real)
    const without = (s: string) => s.replace(/!macro customUnInstall\r?\n[\s\S]*?!macroend/, '')
    expect(without(test)).toBe(without(real))
    expect(test).toMatch(/!macro customUnInstallCheck\b/)
    expect(test).toMatch(/!macro customCheckAppRunning\b/)
  })

  it('refuses a file without exactly one customUnInstall (it would not know what it changed)', () => {
    expect(() => testInclude('; nothing here')).toThrow()
  })
})
