import { describe, expect, it } from 'vitest'
import { dialogPlan } from '../src/pickers.js'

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

  it('saves renders as .mp4 with the suggested path', () => {
    expect(dialogPlan({ kind: 'renderTo', defaultPath: 'C:/p/My video.mp4' })).toEqual({
      type: 'save',
      options: { title: 'Render video', defaultPath: 'C:/p/My video.mp4', filters: [{ name: 'MP4 video', extensions: ['mp4'] }] },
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

  it('refuses anything else', () => {
    expect(dialogPlan({ kind: 'readFile', path: 'C:/secret' })).toBeNull()
    expect(dialogPlan(null)).toBeNull()
  })
})
