// Fails if any production dependency has a disallowed license or is a Remotion package.
// TypeScript workspace packages (pnpm-workspace.yaml): packages/project, packages/scene, apps/studio, apps/desktop
// (the Electron shell), tests/contract, tests/e2e. The core is Rust; its crates are checked by `cargo deny`.
import { execSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

const ALLOWED = new Set([
  'MIT', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', 'ISC', '0BSD',
  'BlueOak-1.0.0', 'CC0-1.0', 'Python-2.0',
  'Unlicense', 'CC-BY-4.0', 'MPL-2.0',
])
const BANNED_NAME = /^(@remotion\/|remotion$)/

function licenseOk(expr) {
  const cleaned = String(expr).replace(/[()]/g, ' ')
  // OR: any alternative allowed. AND: every part must be allowed.
  return cleaned.split(/\s+OR\s+/i).some((alt) =>
    alt.split(/\s+AND\s+/i).every((id) => ALLOWED.has(id.trim())),
  )
}

function workspaceHasProdDeps(root = '.') {
  const files = [join(root, 'package.json')]
  for (const dir of ['packages', 'apps', 'tests']) {
    if (!existsSync(join(root, dir))) continue
    for (const e of readdirSync(join(root, dir), { withFileTypes: true })) {
      if (e.isDirectory()) files.push(join(root, dir, e.name, 'package.json'))
    }
  }
  return files.some(
    (f) => existsSync(f) && Object.keys(JSON.parse(readFileSync(f, 'utf8')).dependencies ?? {}).length > 0,
  )
}

/** Returns { ok, messages }. Fails closed on unparseable or empty output. */
export function evaluate(out, hasProdDeps) {
  const start = out.indexOf('{')
  let data
  try {
    data = start >= 0 ? JSON.parse(out.slice(start)) : undefined
  } catch {
    data = undefined
  }
  if (data === undefined || typeof data !== 'object' || data === null) {
    return { ok: false, messages: ['Could not parse JSON from `pnpm licenses list`. Output was:\n' + out] }
  }
  const problems = []
  let count = 0
  for (const [license, pkgs] of Object.entries(data)) {
    for (const pkg of pkgs) {
      count++
      if (BANNED_NAME.test(pkg.name)) problems.push(`${pkg.name}: banned package`)
      else if (!licenseOk(license)) problems.push(`${pkg.name}: ${license}`)
    }
  }
  if (count === 0 && hasProdDeps) {
    problems.push('No packages reported, but the workspace declares production dependencies.')
  }
  return { ok: problems.length === 0, messages: problems }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const out = execSync('pnpm licenses list --prod --json -r', {
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
    shell: true,
  })
  const { ok, messages } = evaluate(out, workspaceHasProdDeps())
  if (!ok) {
    console.error('License check failed:\n' + messages.join('\n'))
    process.exit(1)
  }
  console.log('License check passed.')
}
