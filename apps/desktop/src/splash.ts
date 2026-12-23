// The loading screen: only the app's logo, floating on the desktop in a transparent window while the core starts (it
// used to be several seconds of nothing); closed when the studio window is ready. No words, no backdrop (the user's
// call). It plays the icon's own loop (assets/loading.webm, made with MiniMax H3 from the icon as first and last frame:
// the film runs and a light traces the infinity; DESIGN.md §9). Plain HTML, no script; a still for reduced motion.
import path from 'node:path'
import { pathToFileURL } from 'node:url'

export type SplashMedia = { video: string; still: string }

/** The loop and its still as file URLs. Packaged, they sit outside the asar archive (video streams from a real file). */
export function splashMedia(assetsDir: string, packaged: boolean): SplashMedia {
  const dir = packaged ? assetsDir.replace(/app\.asar([\\/])/, 'app.asar.unpacked$1') : assetsDir
  const url = (f: string) => pathToFileURL(path.win32.isAbsolute(dir) ? path.win32.join(dir, f) : path.join(dir, f)).href
  return { video: url('loading.webm'), still: url('loading.png') }
}

/** The page: the logo loop rises in, with a soft shadow under it, on nothing. It rises when the window is shown
 *  (SPLASH_RISE), as it is made and painted before anyone sees it. */
export function splashPage(media: SplashMedia): string {
  return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src file:; img-src file:; style-src 'unsafe-inline'">
<style>
html,body{margin:0;height:100%;background:transparent;overflow:hidden;cursor:default;user-select:none;-webkit-app-region:drag}
body{display:flex;align-items:center;justify-content:center}
.logo{width:160px;height:160px;border-radius:19%;overflow:hidden;box-shadow:0 14px 30px rgba(0,0,0,.35),0 3px 8px rgba(0,0,0,.25);
  animation:rise 560ms cubic-bezier(.2,.8,.2,1) both;animation-play-state:paused}
video,.still{display:block;width:100%;height:100%;object-fit:cover}
.still{display:none}
video::-webkit-media-controls{display:none !important}
@keyframes rise{from{opacity:0;transform:translateY(8px) scale(.94)}}
@media (prefers-reduced-motion: reduce){*{animation: none !important}video{display:none}.still{display:block}}
</style></head><body>
<div class="logo"><video src="${media.video}" poster="${media.still}" autoplay loop muted playsinline disablepictureinpicture></video><img class="still" src="${media.still}" alt=""></div>
</body></html>`
}

export const SPLASH_RISE = '.logo{animation-play-state:running !important}'

/** The loading screen is made at once but shown only when the start takes longer than this. A quick start (the usual one, once
 *  Windows has the files in memory) goes straight to the studio: the logo would only flash up just before it. */
export const SPLASH_AFTER_MS = 600
/** Shortest time it is seen: long enough to read as the logo (its rise-in is all but over), not a flicker. */
export const SPLASH_SEEN_MS = 400

/** How long the loading screen, painted now, still waits before it is shown. */
export const splashWait = (madeAt: number, now: number): number => Math.max(0, SPLASH_AFTER_MS - (now - madeAt))
/** How long to wait before handing over to the studio window, given when the loading screen was first seen (null: not yet). */
export const splashHold = (seenAt: number | null, now: number): number => (seenAt === null ? 0 : Math.max(0, SPLASH_SEEN_MS - (now - seenAt)))

/** The window: small, frameless and transparent (only the logo shows), centred; no Node, and its page runs no script. */
export function splashOptions(assetsDir: string, platform: string = process.platform) {
  return {
    width: 220,
    height: 220,
    frame: false,
    transparent: true,
    backgroundColor: '#00000000',
    hasShadow: false,
    resizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: false,
    center: true,
    show: false,
    icon: path.join(assetsDir, platform === 'win32' ? 'icon.ico' : 'icon.png'),
    // Script is on only so Chromium draws no player controls on the loop; the page's CSP still blocks every script.
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false, javascript: true },
  }
}
