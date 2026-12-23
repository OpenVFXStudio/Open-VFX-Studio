// The way from the home screen into the editor: the picture on the wall becomes the viewer's, the film lies down where the
// timeline is. It lies over the editor, which can be used from its first moment.
import { motionOn } from '../ui/motion'
import type { Stage } from './stage/stage'

/** From the click's answer to the editor alone, in ms. */
const FLY = 300
const FADE = 80

export type OnWall = { image: CanvasImageSource; aspect: number; dim: number }

/** `wall`: the picture as it hung in the page's `box` (null: another project was opened, or none was there). */
export function enterEditor(wall: OnWall | null, box: DOMRect, stage: Stage | null): void {
  if (!motionOn() || !box.width) return stage?.close()
  const over = document.createElement('div')
  over.className = 'home-enter'
  over.setAttribute('aria-hidden', 'true')
  if (stage) over.append(stage.canvas)
  let pic: HTMLElement | null = null
  if (wall) {
    const img = wall.image as HTMLElement
    pic = img instanceof HTMLCanvasElement ? img : (img.cloneNode() as HTMLElement)
    // As it filled the wall.
    const high = Math.max(box.width / wall.aspect, box.height)
    const wide = high * wall.aspect
    Object.assign(pic.style, { width: `${wide}px`, height: `${high}px`, left: `${box.left + (box.width - wide) / 2}px`, top: `${box.top + (box.height - high) * (wall.aspect < 1 ? 0.42 : 0.5)}px`, filter: `brightness(${wall.dim})` })
    over.prepend(pic)
  }
  document.body.append(over)
  const began = performance.now()
  const find = () => {
    const view = document.querySelector('[data-testid=preview-stage]')?.getBoundingClientRect()
    const line = document.querySelector('[data-testid=timeline-canvas]')?.getBoundingClientRect()
    if (!view?.width && performance.now() - began < 150) return void requestAnimationFrame(find)
    const left = Math.max(80, FLY - (performance.now() - began))
    if (stage) void stage.leave(line?.width ? { x: line.left, y: line.top + 26 + Math.max(0, line.height - 26) * 0.4, w: line.width, h: 52 } : { x: 0, y: innerHeight, w: innerWidth, h: 52 }, left)
    if (pic && view?.width) {
      const at = pic.getBoundingClientRect()
      pic.style.transformOrigin = '0 0'
      pic.animate([{ transform: 'none' }, { transform: `translate(${view.left - at.left}px, ${view.top - at.top}px) scale(${view.width / at.width}, ${view.height / at.height})`, filter: 'brightness(1)' }], { duration: left, easing: 'cubic-bezier(.3,0,.1,1)', fill: 'forwards' })
    }
    const gone = over.animate([{ opacity: 1 }, { opacity: 0 }], { delay: pic && view?.width ? left : 0, duration: FADE, fill: 'forwards' })
    const end = () => {
      stage?.close()
      over.remove()
    }
    gone.onfinish = end
    // (A window that is hidden finishes no animation.)
    setTimeout(end, left + FADE + 200)
  }
  requestAnimationFrame(find)
}
