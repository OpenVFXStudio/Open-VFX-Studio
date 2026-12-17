// The smokes drive the app with test projects (and the recorder one records the real screen): an installed OVS must
// never run them, and a smoke that cannot start says so instead of passing quietly.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const main = readFileSync(fileURLToPath(new URL('../src/main.ts', import.meta.url)), 'utf8')
const script = readFileSync(fileURLToPath(new URL('../smoke-recorder.mjs', import.meta.url)), 'utf8')

describe('the smokes', () => {
  it('run only from the source tree, never in a packaged app', () => {
    expect(main).toContain("const desktopSmoke = !app.isPackaged && process.env.OVS_DESKTOP_SMOKE === '1'")
    expect(main).toContain("const recorderSmoke = !app.isPackaged && process.env.OVS_RECORDER_SMOKE === '1'")
  })

  it('fail the recording smoke when there is no core or recorder', () => {
    expect(main).toMatch(/if \(!s \|\| !rec\) \{\s*log\('OVS_RECORDER_SMOKE FAILED no core session or recorder'\)\s*process\.exitCode = 1/)
  })

  it('warn before recording the real desktop, and clean up after a timeout or a failed launch', () => {
    expect(script).toMatch(/records your real desktop/)
    expect(script).toContain("child.on('error'")
    expect(script).toMatch(/OVS_RECORDER_SMOKE project /)
  })
})

describe('a source-tree run', () => {
  it('sets its own userData before the lock is taken, and leaves app.json to the installed app', () => {
    expect(main).toMatch(/if \(!app\.isPackaged\) \{\s*const dev = devUserDataDir\(process\.argv, app\.getPath\('appData'\)\)\s*if \(dev\) app\.setPath\('userData', dev\)/)
    expect(main.indexOf("app.setPath('userData', dev)")).toBeLessThan(main.indexOf('app.requestSingleInstanceLock()'))
    expect(main).toContain('if (!smoke && (app.isPackaged || process.env.OVS_HOME))')
  })
})
