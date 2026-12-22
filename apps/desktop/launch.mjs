// Runs the built app with this package's Electron, under our own name and dev icon (devElectron.mjs). In dev the shell starts the release
// core from the workspace (target/release/ovs[.exe]), so build it first: `cargo build --release -p ovs`.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { devElectron } from './devElectron.mjs'

const ovs = fileURLToPath(new URL(`../../target/release/ovs${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url))
if (!existsSync(ovs)) process.stderr.write(`note: ${ovs} not found (run \`cargo build --release -p ovs\`); only an already-running core can be used\n`)
const child = spawn(devElectron(), [fileURLToPath(new URL('.', import.meta.url))], { stdio: 'inherit', env: { ...process.env } })
child.on('exit', (code) => process.exit(code ?? 0))
