import { describe, expect, it } from 'vitest'
import { dialogPlan, revealTarget } from '../src/pickers.js'

describe('dialogPlan', () => {
  it('opens folder pickers for projects and a multi-file picker for media', () => {
    expect(dialogPlan({ kind: 'newProject' })).toMatchObject({ type: 'open', options: { properties: ['openDirectory', 'createDirectory'] } })
    expect(dialogPlan({ kind: 'openProject' })).toMatchObject({ type: 'open', options: { properties: ['openDirectory'] } })
    const media = dialogPlan({ kind: 'importMedia' })
    expect(media).toMatchObject({ type: 'open', options: { properties: ['openFile', 'multiSelections'] } })
    expect(media?.type === 'open' && media.options.filters?.[0]?.extensions).toContain('mp4')
  })

  it('picks one add-on file, filtered to .safetensors, titled in the studio\'s language', () => {
    const en = dialogPlan({ kind: 'addonFile' })
    expect(en).toMatchObject({ type: 'open', options: { title: 'Add a LoRA file', properties: ['openFile'] } })
    expect(en?.type === 'open' && en.options.filters).toEqual([{ name: 'LoRA files (.safetensors)', extensions: ['safetensors'] }, { name: 'All files', extensions: ['*'] }])
    expect(dialogPlan({ kind: 'addonFile', lang: 'ko' })).toMatchObject({ options: { title: 'LoRA 파일 추가', filters: [{ name: 'LoRA 파일 (.safetensors)' }, { name: '모든 파일' }] } })
  })

  it('picks LUTs, .cube only', () => {
    expect(dialogPlan({ kind: 'lutFile' })).toEqual({ type: 'open', options: { title: 'Add a LUT', properties: ['openFile', 'multiSelections'], filters: [{ name: 'LUT files (.cube)', extensions: ['cube'] }] } })
    expect(dialogPlan({ kind: 'modelsFolder', lang: 'ko' })).toEqual({ type: 'open', options: { title: '모델 폴더', properties: ['openDirectory', 'createDirectory'] } })
    expect(dialogPlan({ kind: 'lutFile', lang: 'ko' })).toMatchObject({ options: { title: 'LUT 추가', filters: [{ name: 'LUT 파일 (.cube)' }] } })
  })

  it('saves renders as .mp4 with the suggested path', () => {
    expect(dialogPlan({ kind: 'renderTo', defaultPath: 'C:/p/My video.mp4' })).toEqual({
      type: 'save',
      options: { title: 'Export video', defaultPath: 'C:/p/My video.mp4', filters: [{ name: 'MP4 video', extensions: ['mp4'] }] },
    })
  })

  it('opens and saves styles as .ovsstyle files, titled in the studio\'s language', () => {
    expect(dialogPlan({ kind: 'styleFile' })).toEqual({
      type: 'open',
      options: { title: 'Import a style', properties: ['openFile'], filters: [{ name: 'OVS styles (.ovsstyle)', extensions: ['ovsstyle'] }] },
    })
    expect(dialogPlan({ kind: 'styleTo', defaultPath: '쉬운 설명.ovsstyle' })).toEqual({
      type: 'save',
      options: { title: 'Export the style', defaultPath: '쉬운 설명.ovsstyle', filters: [{ name: 'OVS styles (.ovsstyle)', extensions: ['ovsstyle'] }] },
    })
    expect(dialogPlan({ kind: 'styleTo', lang: 'ko' })).toMatchObject({ options: { title: '스타일 내보내기', filters: [{ name: 'OVS 스타일 (.ovsstyle)' }] } })
  })

  it('opens and saves subtitle files, and lets them in with the media', () => {
    const open = dialogPlan({ kind: 'subtitleFile' })
    expect(open).toMatchObject({ type: 'open', options: { title: 'Import subtitles', properties: ['openFile'], filters: [{ extensions: ['srt', 'vtt'] }, { name: 'All files' }] } })
    expect(dialogPlan({ kind: 'subtitlesTo', defaultPath: 'C:/p/영상.srt', lang: 'ko' })).toMatchObject({
      type: 'save',
      options: { title: '자막 파일로 저장', defaultPath: 'C:/p/영상.srt', filters: [{ extensions: ['srt'] }, { extensions: ['vtt'] }] },
    })
    const media = dialogPlan({ kind: 'importMedia' })
    expect(media?.type === 'open' && media.options.filters?.[0]?.extensions).toEqual(expect.arrayContaining(['mp4', 'srt', 'vtt']))
  })

  it('refuses anything else', () => {
    expect(dialogPlan({ kind: 'readFile', path: 'C:/secret' })).toBeNull()
    expect(dialogPlan(null)).toBeNull()
  })
})
describe('revealTarget', () => {
  const has = (...files: string[]) => (p: string) => files.includes(p)
  it('shows an existing absolute file, spaces and Korean included', () => {
    const f = 'C:\\Users\\내 폴더\\My Videos\\결과 final.mp4'
    expect(revealTarget(f, has(f))).toBe(f)
  })
  it('falls back to the nearest existing folder when the file is gone', () => {
    const dir = 'C:\\Users\\내 폴더\\My Videos'
    expect(revealTarget(dir + '\\gone.mp4', has(dir))).toBe(dir)
    expect(revealTarget('/home/a/b/gone.mp4', has('/home/a'))).toBe('/home/a')
  })
  it('refuses anything that is not an absolute path string', () => {
    const any = () => true
    for (const bad of [undefined, null, 42, {}, ['C:\\a.mp4'], '', 'a.mp4', '..\\a.mp4', 'file:///C:/a.mp4', 'https://x.test/a.mp4']) expect(revealTarget(bad, any)).toBeNull()
  })
  it('returns null when nothing along the path exists', () => {
    expect(revealTarget('C:\\nope\\a.mp4', () => false)).toBeNull()
  })
})
