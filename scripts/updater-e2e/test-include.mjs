// The test build's installer additions: apps/desktop/installer.nsh as it is, except that its uninstall removes nothing
// from any OVS home. The real one clears <OVS_HOME or ~/.ovs>\runtime, engine, agents and tmp; a test install left
// behind (a stopped run, --keep) and uninstalled later without OVS_HOME would clear the real ~/.ovs.

/** installer.nsh text in, the test build's text out (the same line endings). */
export function testInclude(text) {
  const block = /!macro customUnInstall\r?\n[\s\S]*?!macroend/g
  const found = text.match(block) ?? []
  if (found.length !== 1) throw new Error(`expected one customUnInstall macro in installer.nsh, found ${found.length}`)
  const nl = text.includes('\r\n') ? '\r\n' : '\n'
  return text.replace(block, `!macro customUnInstall${nl}  ; Test build (scripts/updater-e2e): removes nothing from any OVS home.${nl}!macroend`)
}
