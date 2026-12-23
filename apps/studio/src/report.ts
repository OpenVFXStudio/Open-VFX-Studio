// Help › Report a problem: opens the public bug form in the browser with the version of OVS and of the system filled in
// (`.github/ISSUE_TEMPLATE/bug_report.yml`). Nothing else goes with it, no path and no name, and OVS sends nothing: the
// person reads the form, writes the rest and sends it.
import { systemOf, updatesBridge, type System } from './desktop'

const FORM = 'https://github.com/OpenVFXStudio/Open-VFX-Studio/issues/new'

/** "Windows 11 (10.0.26100)": Windows 11 still calls itself 10.0, from build 22000 on. */
export function systemName({ platform, version }: System): string {
  if (platform === 'win32') return `Windows ${Number(version.split('.')[2]) >= 22000 ? 11 : 10} (${version})`
  return `${platform === 'darwin' ? 'macOS' : platform === 'linux' ? 'Linux' : platform} ${version}`
}

export function reportProblem(): void {
  const q = new URLSearchParams({ template: 'bug_report.yml' })
  const version = updatesBridge()?.get()?.version
  if (version) q.set('version', version)
  const system = systemOf()
  if (system) q.set('os', systemName(system))
  // The desktop shell sends http(s) links to the system browser.
  window.open(`${FORM}?${q}`, '_blank', 'noopener,noreferrer')
}
