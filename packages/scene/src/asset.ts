// asset(): a project file's URL, for React scenes (globalThis) and HTML scenes (their window). No React here.
/**
 * Resolve a project-relative asset path to a URL (base overridable via globalThis.__OVS_ASSET_BASE__).
 * Absolute URLs (http:, https:, data:, blob:) pass through unchanged; any other input must be a
 * project-relative path. A suffix in globalThis.__OVS_ASSET_QUERY__ (e.g. '?mt=<mediaToken>', R26) is
 * appended to resolved project paths, because a sandboxed preview iframe cannot send cookies or headers.
 */
export function assetIn(scope: object, path: string): string {
  if (/^(https?:|data:|blob:)/i.test(path)) return path
  const base = (scope as { __OVS_ASSET_BASE__?: string }).__OVS_ASSET_BASE__ ?? '/assets/'
  const clean = path.replace(/\\/g, '/').replace(/^\.?\/+/, '')
  const encoded = clean.split('/').map(encodeURIComponent).join('/')
  const query = (scope as { __OVS_ASSET_QUERY__?: string }).__OVS_ASSET_QUERY__ ?? ''
  return (base.endsWith('/') ? base + encoded : `${base}/${encoded}`) + query
}
