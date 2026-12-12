// A stand-in for `ovs core --headless --port 0` (run as `node fake-ovs.mjs core --headless --port 0`).
// Writes $OVS_HOME/session.json naming its own pid and serves /api/health. FAKE_OVS_MODE:
//   ok (default) | nohealth (health answers 503) | crash (exits 3 at once) | stubborn (ignores stop signals)
// With --exit-on-stdin-eof (the parent lifeline) it stops once stdin reaches EOF. On a stop (stdin EOF, or a signal)
// it writes $OVS_HOME/graceful naming what stopped it ('stdin-eof' or the signal) and exits 0, leaving session.json
// behind (like a core that did not get to clean up), so the shell's own cleanup is what the tests observe.
// FAKE_OVS_VERSION: the version its /api/health reports (default 0.0.0).
import { writeFileSync } from 'node:fs'
import http from 'node:http'
import path from 'node:path'

const home = process.env.OVS_HOME
const mode = process.env.FAKE_OVS_MODE ?? 'ok'
const token = 'fake-token-123'
process.stderr.write(`fake ovs: starting in ${mode} mode\n`)
writeFileSync(
  path.join(home, 'fake-launch.json'),
  JSON.stringify({
    pid: process.pid,
    argv: process.argv.slice(2),
    env: Object.fromEntries(['OVS_HOME', 'OVS_STUDIO_DIST', 'OVS_SCENE_RUNTIME', 'OVS_CHROME', 'OVS_ESBUILD'].map((k) => [k, process.env[k]])),
  }),
)
if (mode === 'crash') {
  process.stderr.write('fake ovs: boom, cannot bind\n')
  process.exit(3)
}

const graceful = (why) => {
  if (mode === 'stubborn') return process.stderr.write(`fake ovs: ignoring stop (${why})\n`)
  writeFileSync(path.join(home, 'graceful'), why)
  process.exit(0)
}
for (const sig of ['SIGTERM', 'SIGINT', 'SIGBREAK']) process.on(sig, () => graceful(sig))
if (process.argv.includes('--exit-on-stdin-eof')) {
  process.stdin.on('end', () => graceful('stdin-eof'))
  process.stdin.on('error', () => graceful('stdin-eof'))
  process.stdin.resume()
}

const server = http.createServer((req, res) => {
  if (req.url === '/api/health' && mode !== 'nohealth' && req.headers.authorization === `Bearer ${token}`) {
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: true, version: process.env.FAKE_OVS_VERSION ?? '0.0.0' }))
    return
  }
  if (mode === 'nohealth') process.stderr.write('fake ovs: health is down\n')
  res.writeHead(503).end()
})
server.listen(0, '127.0.0.1', () => {
  const { port } = server.address()
  writeFileSync(path.join(home, 'session.json'), JSON.stringify({ port, token, pid: process.pid }))
  process.stdout.write(`ovs core listening on http://127.0.0.1:${port}\n`)
})
