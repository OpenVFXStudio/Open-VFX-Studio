// The app's mark in the title bar and the agent window's head: on a clear ground, drawn for its size (src/mark, put there by
// apps/desktop/make-icons.mjs). The page takes the file made for the screen's scale and gives it its own size, so each of its
// pixels is one of the screen's: 20 px at 100 %, 24 at 125 %, 32 at 150 %, 40 at 200 %.
import x1 from '../mark/clear-20.png'
import x125 from '../mark/clear-24.png'
import x15 from '../mark/clear-32.png'
import x2 from '../mark/clear-40.png'

export function AppMark() {
  return <img className="app-mark" src={x1} srcSet={`${x1} 1x, ${x125} 1.25x, ${x15} 1.5x, ${x2} 2x`} alt="" aria-hidden="true" draggable={false} />
}
