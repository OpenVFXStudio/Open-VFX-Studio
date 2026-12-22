// The one drawing of a caption with a look, shared by the preview (in the studio's page) and the render (a page of its
// own): what each field does, what is default, and how the words are laid out.
import { describe, expect, it } from 'vitest'
import { JSDOM } from 'jsdom'
import { CAPTION_DEFAULTS, captionSize, drawCaption, shownLook } from '../src/caption'
import { drawPlain } from '../src/caption-plain'

const frame = { width: 1920, height: 1080 }
function drawn(text: string, look = {}, size = frame) {
  const root = new JSDOM('<!doctype html><body><div id="r"></div></body>').window.document.getElementById('r')!
  drawCaption(root, text, look, size)
  const box = root.firstElementChild as HTMLElement
  return { root, box, words: box.firstElementChild as HTMLElement }
}

describe('a caption with a look', () => {
  it('is sized for the frame: the same share of a wide and of a tall picture', () => {
    expect(captionSize(1920, 1080)).toBe(56)
    expect(captionSize(1080, 1920)).toBe(56)
    expect(captionSize(3840, 2160)).toBe(112)
  })

  it('with nothing set has every default, and only what is set changes', () => {
    expect(shownLook({}, frame)).toEqual({ ...CAPTION_DEFAULTS, size: 56, outline: 4 })
    expect(shownLook({ color: '#ffcc00', outline: 0 }, frame)).toEqual({ ...CAPTION_DEFAULTS, size: 56, color: '#ffcc00', outline: 0 })
  })

  it('puts the words where its place says, moved by dx and dy, never wider than its width', () => {
    expect(drawn('a').root.style.cssText).toMatch(/bottom: 86px/)
    expect(drawn('a', { place: 'top', dy: 10 }).root.style.cssText).toMatch(/top: 96px/)
    expect(drawn('a', { place: 'bottom', dy: 10 }).root.style.cssText).toMatch(/bottom: 76px/)
    const { root } = drawn('a', { width: 50, dx: 100 })
    expect(root.style.left).toBe('580px')
    expect(root.style.width).toBe('960px')
    expect(drawn('a', { place: 'middle' }).root.style.cssText).toMatch(/top: 0px/)
  })

  it('takes nothing from the page it is in, and does not take the pointer', () => {
    const { root } = drawn('a')
    expect(root.style.getPropertyValue('all')).toBe('initial')
    expect(root.style.pointerEvents).toBe('none')
  })

  it('shows the words as written: no markup, its own line breaks, Korean broken between words', () => {
    const { words } = drawn('<b>첫 줄</b>\n둘째 줄')
    expect(words.textContent).toBe('<b>첫 줄</b>\n둘째 줄')
    expect(words.querySelector('b')).toBeNull()
    expect(words.style.whiteSpace).toBe('pre-wrap')
    expect(words.style.wordBreak).toBe('keep-all')
    expect(words.style.overflowWrap).toBe('anywhere')
  })

  it('has a box only when one is asked for and is not clear', () => {
    expect(drawn('a').box.style.background).toBe('')
    expect(drawn('a', { background: '#101010' }).box.style.backgroundColor).toBe('rgba(16, 16, 16, 0.7)')
    expect(drawn('a', { background: '#101010', backgroundOpacity: 25 }).box.style.backgroundColor).toBe('rgba(16, 16, 16, 0.25)')
    expect(drawn('a', { background: '#101010', backgroundOpacity: 0 }).box.style.background).toBe('')
  })

  it('the word being said: another colour, a box behind it, and with reveal the words after it not there yet', () => {
    const words = ['One', ' two,', '\nthree']
    const said = (look: object, at: number) => {
      const root = new JSDOM('<!doctype html><body><div id="r"></div></body>').window.document.getElementById('r')!
      drawCaption(root, words.join(''), { outline: 0, ...look }, frame, { words, at })
      return { root, spans: [...root.querySelectorAll('span')] }
    }
    const { root, spans } = said({ spoken: 'color' }, 1)
    expect(root.textContent).toBe('One two,\nthree')
    expect(spans.map((s) => [s.textContent, s.style.color, s.style.visibility])).toEqual([['One', '', ''], ['two,', 'rgb(255, 225, 74)', ''], ['three', '', '']])
    expect(said({ spoken: 'color', spokenColor: '#00ff00' }, 0).spans[0]!.style.color).toBe('rgb(0, 255, 0)')
    expect(said({ spoken: 'color' }, -1).spans.every((s) => !s.style.color)).toBe(true)
    expect(said({ spoken: 'color', reveal: true }, 0).spans.map((s) => s.style.visibility)).toEqual(['', 'hidden', 'hidden'])
    expect(said({ reveal: true }, 1).spans.map((s) => s.style.visibility + s.style.color)).toEqual(['', '', 'hidden'])
    // The outline is under all the letters, not over the word before.
    const outlined = said({ spoken: 'color', outline: 4 }, 1)
    expect(outlined.spans).toHaveLength(6)
    expect(outlined.spans[1]!.style.color).toBe('')
    expect(outlined.spans[4]!.style.color).toBe('rgb(255, 225, 74)')
  })

  it('without a look: the plain letters of older projects on their own lines, and wrapped when they are wider than the picture', () => {
    const root = new JSDOM('<!doctype html><body><div id="r"></div></body>').window.document.getElementById('r')!
    const wide = (px: number) => Object.defineProperty(root.ownerDocument.defaultView!.HTMLElement.prototype, 'offsetWidth', { value: px, configurable: true })
    expect(drawPlain(root, 'a line\nanother', frame)).toBe(false)
    const words = root.firstElementChild as HTMLElement
    expect([words.style.whiteSpace, words.style.fontSize, words.style.fontWeight]).toEqual(['pre', '56px', '400'])
    wide(1921)
    expect(drawPlain(root, 'far too long', frame)).toBe(true)
    expect(root.style.width).toBe('1728px')
    // Its last line 12 % above the bottom.
    expect(root.style.bottom).toBe('129px')
    expect((root.firstElementChild!.firstElementChild as HTMLElement).style.whiteSpace).toBe('pre-wrap')
  })

  it('draws again in place: the second drawing leaves nothing of the first', () => {
    const { root } = drawn('a', { background: '#101010', place: 'top' })
    drawCaption(root, 'b', {}, frame)
    expect(root.childElementCount).toBe(1)
    expect(root.textContent).toBe('b')
    expect(root.style.top).toBe('')
  })
})
