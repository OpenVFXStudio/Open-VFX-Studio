// The app's mark in the title bar and the agent window's head: on a clear ground, or on its dark tile where the ground is as
// green as the mark (the home screen), drawn for its size (src/mark, put there by
// apps/desktop/make-icons.mjs). The page takes the file made for the screen's scale and gives it its own size, so each of its
// pixels is one of the screen's: 20 px at 100 %, 24 at 125 %, 32 at 150 %, 40 at 200 %.
import x1 from '../mark/clear-20.png'
import x125 from '../mark/clear-24.png'
import x15 from '../mark/clear-32.png'
import x2 from '../mark/clear-40.png'
import t1 from '../mark/icon-20.png'
import t125 from '../mark/icon-24.png'
import t15 from '../mark/icon-32.png'
import t2 from '../mark/icon-40.png'

export function AppMark({ tile = false }: { tile?: boolean }) {
  const [a, b, c, d] = tile ? [t1, t125, t15, t2] : [x1, x125, x15, x2]
  return <img className="app-mark" src={a} srcSet={`${a} 1x, ${b} 1.25x, ${c} 1.5x, ${d} 2x`} alt="" aria-hidden="true" draggable={false} />
}
