// One OVS at a time: launching it again (the shortcut, or an agent opening OVS) brings the open window forward and
// opens the project it was given, instead of a second window on the same core.
import { describe, expect, it } from 'vitest'
import path from 'node:path'
import { devUserDataDir, onSecondInstance, projectArg } from '../src/instance.js'

describe('projectArg', () => {
  it('the first argument that is not a flag, after the app (packaged) or electron and the app folder (dev)', () => {
    expect(projectArg(['OVS.exe', 'D:/영상/My film'], true)).toBe('D:/영상/My film')
    expect(projectArg(['electron.exe', 'C:/repo/apps/desktop', '--remote-debugging-port=9333', 'D:/p'], false)).toBe('D:/p')
    expect(projectArg(['OVS.exe', '--allow-file-access-from-files'], true)).toBeNull()
    expect(projectArg(['electron.exe', 'C:/repo/apps/desktop'], false)).toBeNull()
  })
})

describe('onSecondInstance', () => {
  const fakeWin = (minimized: boolean) => {
    const calls: string[] = []
    return {
      calls,
      win: {
        isMinimized: () => minimized,
        restore: () => calls.push('restore'),
        show: () => calls.push('show'),
        focus: () => calls.push('focus'),
      },
    }
  }

  it('brings the open window forward (restoring it when minimized)', () => {
    const w = fakeWin(true)
    const opened: string[] = []
    onSecondInstance(w.win, ['OVS.exe'], true, (d) => opened.push(d))
    expect(w.calls).toEqual(['restore', 'show', 'focus'])
    expect(opened).toEqual([])
  })

  it('opens the project the second launch was given', () => {
    const w = fakeWin(false)
    const opened: string[] = []
    onSecondInstance(w.win, ['OVS.exe', 'D:/영상/My film'], true, (d) => opened.push(d))
    expect(w.calls).toEqual(['show', 'focus'])
    expect(opened).toHaveLength(1)
    expect(opened[0]!.replace(/\\/g, '/')).toMatch(/D:\/영상\/My film$/)
  })

  it('no window yet (still starting): nothing to bring forward', () => {
    const opened: string[] = []
    expect(() => onSecondInstance(null, ['OVS.exe'], true, (d) => opened.push(d))).not.toThrow()
  })
})

describe('devUserDataDir (a source-tree run must not share the installed app\'s settings or its single-instance lock)', () => {
  it('is its own folder next to the installed one', () => {
    expect(devUserDataDir(['electron.exe', '.'], 'C:/Users/me/AppData/Roaming')).toBe(path.join('C:/Users/me/AppData/Roaming', 'desktop-dev'))
  })

  it('keeps a --user-data-dir the launch was given', () => {
    expect(devUserDataDir(['electron.exe', '.', '--user-data-dir=D:/x'], 'C:/a')).toBeNull()
    expect(devUserDataDir(['electron.exe', '.', '--user-data-dir', 'D:/x'], 'C:/a')).toBeNull()
  })
})
