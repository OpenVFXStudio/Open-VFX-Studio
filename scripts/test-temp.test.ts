import { spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'

const here = import.meta.dirname
const toml = path.join(here, '..', '.cargo', 'config.toml')
let temp = ''
beforeEach(() => {
  temp = mkdtempSync(path.join(tmpdir(), 'ovs temp 임시 '))
})
afterEach(() => rmSync(temp, { recursive: true, force: true }))

/** Runs a program as Cargo does: `runner` from the config, then the program and its arguments. */
function cargoRuns(program: string, args: string[]) {
  const line = /^runner = (\[.*\])$/m.exec(readFileSync(toml, 'utf8'))![1]!
  const [command, ...first] = JSON.parse(line) as [string, ...string[]]
  const env = { ...env0(), CARGO_MANIFEST_DIR: path.join(here, '..', 'crates', 'ovs') }
  return spawnSync(command, [...first, program, ...args], { env, encoding: 'utf8', cwd: temp })
}
const env0 = () => ({ ...process.env, TMP: temp, TEMP: temp, TMPDIR: temp, OVS_KEEP_TEST_DIRS: '' })
const left = () => (existsSync(path.join(temp, 'ovs-tests')) ? readdirSync(path.join(temp, 'ovs-tests')) : [])

/** Node itself as a program Cargo built. */
function program(name: string): string {
  const file = path.join(temp, name + path.extname(process.execPath))
  try {
    linkSync(process.execPath, file)
  } catch {
    copyFileSync(process.execPath, file)
  }
  return file
}

describe('the temporary folder of a test run', () => {
  const leaves = `const fs=require('fs'),os=require('os'),p=require('path');const d=p.join(os.tmpdir(),'left 남음');fs.mkdirSync(d);fs.writeFileSync(p.join(d,'x'),'x');console.log(os.tmpdir(),process.argv.slice(1).join('|'));process.exit(3)`
  const run = (env: Record<string, string> = {}) =>
    spawnSync(process.execPath, ['--input-type=module', '-e', `import { useTestTemp } from ${JSON.stringify(new URL('./test-temp.mjs', import.meta.url).href)}\nimport { spawnSync } from 'node:child_process'\nuseTestTemp()\nconst r = spawnSync(process.execPath, ['-e', ${JSON.stringify(leaves)}, '--', 'a b'], { stdio: 'inherit' })\nprocess.exitCode = r.status`], {
      env: { ...env0(), ...env },
      encoding: 'utf8',
    })

  it('is used by what the run starts, and gone after a failed one', () => {
    const r = run()
    expect(r.status).toBe(3)
    expect(r.stdout).toContain(path.join(temp, 'ovs-tests'))
    expect(left()).toEqual([])
  })

  it('is what Cargo gives a test program, and only that', () => {
    const test = cargoRuns(program('all-23ad8feb16e7ffce'), ['-e', leaves, '--', 'a b', '--exact'])
    expect(test.stderr).toBe('')
    expect(test.status).toBe(3)
    expect(test.stdout).toContain(path.join(temp, 'ovs-tests'))
    expect(test.stdout.trimEnd()).toMatch(/ a b\|--exact$/)
    expect(left()).toEqual([])
    const app = cargoRuns(program('ovs'), ['-e', leaves])
    expect(app.status).toBe(3)
    expect(app.stdout).not.toContain(path.join(temp, 'ovs-tests'))
  })

  it('stays when asked to', () => {
    run({ OVS_KEEP_TEST_DIRS: '1' })
    expect(left()).toHaveLength(1)
    // The next run leaves it alone.
    run()
    expect(left()).toHaveLength(1)
  })

  it('goes with the next run when the run was ended by force, unless it still runs', () => {
    const gone = spawnSync(process.execPath, ['-e', '']).pid
    for (const pid of [gone, process.pid]) mkdirSync(path.join(temp, 'ovs-tests', `${pid}-abc123`), { recursive: true })
    run()
    expect(left()).toEqual([`${process.pid}-abc123`])
  })
})
