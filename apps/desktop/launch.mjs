// Runs the built app with the electron binary from this package's dependency. In dev the shell starts the release
// core from the workspace (target/release/ovs[.exe]), so build it first: `cargo build --release -p ovs`.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'

const ovs = fileURLToPath(new URL(`../../target/release/ovs${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url))
if (!existsSync(ovs)) process.stderr.write(`note: ${ovs} not found (run \`cargo build --release -p ovs\`); only an already-running core can be used\n`)
const electron = createRequire(import.meta.url)('electron')
const child = spawn(electron, [fileURLToPath(new URL('.', import.meta.url))], { stdio: 'inherit', env: { ...process.env } })
child.on('exit', (code) => process.exit(code ?? 0))
