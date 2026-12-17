// Entry for dist/effect-host.js, the script of the effect host page: the render's config is on the window before it;
// the studio posts its config (effect-host.ts, effectHostMain).
import { effectHostMain } from './effect-host'

effectHostMain(window)
