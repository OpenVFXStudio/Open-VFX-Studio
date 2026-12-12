// The app mark for the title bar and the favicon: the app icon at 64 px (src/app-mark.png, made from the master by
// apps/desktop/make-icons.mjs). Its black tile reads on a dark and a light bar.
import mark from '../app-mark.png'

export function AppMark() {
  return <img className="app-mark" src={mark} alt="" aria-hidden="true" draggable={false} />
}
