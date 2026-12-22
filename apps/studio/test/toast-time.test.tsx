// Which toasts go by themselves (ui/toastTime.ts).
import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Toast } from '../src/panels/Layout'
import { useStudio } from '../src/store'
import { toastTime } from '../src/ui/toastTime'

const show = (text: string, about?: Parameters<ReturnType<typeof useStudio.getState>['showToast']>[1]) => act(() => useStudio.getState().showToast(text, about))
const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms))
const there = () => useStudio.getState().toast

describe('how long a toast stays', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    useStudio.setState({ lang: 'en', toast: null, toastAbout: null })
    render(<Toast />)
  })
  afterEach(() => {
    cleanup()
    vi.useRealTimers()
  })

  it('one that only tells goes by itself, later when there is more to read', () => {
    show('Nothing to undo.')
    wait(5900)
    expect(there()).toBe('Nothing to undo.')
    wait(200)
    expect(there()).toBeNull()
    show('x'.repeat(150))
    wait(12_000)
    expect(there()).not.toBeNull()
    wait(1000)
    expect(there()).toBeNull()
  })

  it('a new one has its whole time', () => {
    show('One')
    wait(5000)
    show('Two')
    wait(5000)
    expect(there()).toBe('Two')
  })

  it('one that asks or says a result is ready waits; one that offers help goes after a while', () => {
    show('Recording kept', { open: { dir: 'C:/x' } })
    wait(60_000)
    expect(there()).toBe('Recording kept')
    show('Made with Neon', { assets: ['a'] })
    wait(60_000)
    expect(there()).toBe('Made with Neon')
    expect(toastTime('In the way', { leaveOut: () => {} })).toBe(12_000)
  })

  it('stays while the focus is in it', () => {
    show('In the way', { leaveOut: () => {} })
    act(() => screen.getByRole('button').focus())
    wait(30_000)
    expect(there()).toBe('In the way')
    act(() => screen.getByRole('button').blur())
    wait(12_100)
    expect(there()).toBeNull()
  })

  it('goes with its language', () => {
    show('Made with Neon', { assets: ['a'] })
    act(() => useStudio.setState({ lang: 'ko' }))
    expect(there()).toBeNull()
  })
})
