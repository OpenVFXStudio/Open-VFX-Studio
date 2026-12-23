// Letting go of a <video> or an <audio>. Taking it off the page is not enough: the browser keeps its file, its buffers and
// its decoder until the element itself is collected, which happens late, and never for one that has gone through Web Audio
// (measured: a gigabyte of the graphics card for a minute of play). Without its file it holds nothing.
export function letGo(el: HTMLMediaElement): void {
  if (!el.paused) el.pause()
  if (el.srcObject) el.srcObject = null
  el.removeAttribute('src')
  el.load()
}
