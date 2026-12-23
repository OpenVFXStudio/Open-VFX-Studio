// Cargo starts what it built through this (`runner` in .cargo/config.toml): a test program with a temporary folder of
// its own (test-temp.mjs), any other (`cargo run`) as it is.
import { spawnSync } from 'node:child_process'
import { useTestTemp } from './test-temp.mjs'

// Started with `node -e`, so there is no script in it.
const [program, ...args] = process.argv.slice(1)
// Only test programs keep the hash Cargo gives a program (`all-23ad8feb16e7ffce.exe`), wherever they lie.
if (/-[0-9a-f]{16}(\.exe)?$/.test(program)) useTestTemp()
// Ctrl+C reaches the program too; this one waits for it and cleans up.
process.on('SIGINT', () => {})
const r = spawnSync(program, args, { stdio: 'inherit' })
if (r.error) console.error(`${program}: ${r.error.message}`)
process.exitCode = r.status ?? 1
