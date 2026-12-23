import path from 'node:path'
import { describe, expect, it } from 'vitest'
import { videosDir } from '../src/chooseCore'

describe('videosDir', () => {
  const system = () => 'E:/Videos'
  it('is the system’s own, wherever it lies', () => {
    expect(videosDir({}, true, system)).toBe('E:/Videos')
    // The installed app's home may be set as well.
    expect(videosDir({ OVS_HOME: 'C:/h' }, true, system)).toBe('E:/Videos')
  })
  it('a run from the source with a home of its own keeps to it', () => {
    expect(videosDir({ OVS_HOME: 'C:/h' }, false, system)).toBe(path.join('C:/h', 'Videos'))
    expect(videosDir({ OVS_HOME: 'C:/h', OVS_VIDEOS: 'C:/v' }, false, system)).toBe('C:/v')
  })
  it('is left to the core when the system has none', () => {
    const none = () => {
      throw new Error("Failed to get 'videos' path")
    }
    expect(videosDir({}, true, none)).toBeUndefined()
  })
})
