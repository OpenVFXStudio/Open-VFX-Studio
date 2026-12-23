// @vitest-environment jsdom
// The fonts offered: those of the list this computer has, each name in its own face.
import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.resetModules()
})

/** A computer with these fonts: words set in one of them are wider than in a fallback. */
async function having(...here: string[]) {
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation((() => {
    const g = { font: '', measureText: () => ({ width: here.some((f) => g.font.includes(`"${f}"`)) ? 200 : 100 }) }
    return g
  }) as never)
  const { FontRow } = await import('../src/words/rows')
  render(<FontRow label="Font" value="Malgun Gothic" held={false} onChange={() => {}} />)
  return screen.getAllByRole('option') as HTMLOptionElement[]
}

describe('the fonts', () => {
  it('offer the Japanese and Chinese ones of Windows that are here, and none that is not', async () => {
    const names = (await having('Malgun Gothic', 'Yu Gothic', 'Meiryo', 'Microsoft YaHei', 'Microsoft JhengHei')).map((o) => o.value)
    expect(names).toEqual(['Malgun Gothic', 'Yu Gothic', 'Meiryo', 'Microsoft YaHei', 'Microsoft JhengHei'])
  })
  it('show each name in its own face', async () => {
    for (const o of await having('Malgun Gothic', 'Impact')) expect(o.style.fontFamily.replaceAll('"', '')).toBe(o.value)
  })
})
