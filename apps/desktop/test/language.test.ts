// The shell's own words (system dialogs) follow the language the studio picked, and remember it for the next start.
import { describe, expect, it } from 'vitest'
import { dialogPlan } from '../src/pickers.js'
import { LANGUAGES } from '../../studio/src/i18n/prefs.js'
import { langFromPage, parseSavedLanguage, shellLang, shellText } from '../src/language.js'
import { LANGS } from '../src/words/index.js'

describe('language in the shell', () => {
  it('has the languages the studio has', () => {
    expect([...LANGS].sort()).toEqual(LANGUAGES.map((l) => l.id).sort())
  })

  it('takes only languages it has from the page', () => {
    expect(langFromPage('ko')).toBe('ko')
    expect(langFromPage('en')).toBe('en')
    expect(langFromPage('xx')).toBeNull()
    expect(langFromPage({ evil: true })).toBeNull()
  })

  it('reads the saved choice; anything unreadable is none', () => {
    expect(parseSavedLanguage('{"lang":"ko","pref":"system"}')).toEqual({ lang: 'ko', pref: 'system' })
    expect(parseSavedLanguage('{"lang":"en","pref":"en"}')).toEqual({ lang: 'en', pref: 'en' })
    expect(parseSavedLanguage('{"lang":"xx","pref":"zz"}')).toEqual({ lang: null, pref: null })
    expect(parseSavedLanguage('not json')).toEqual({ lang: null, pref: null })
    expect(parseSavedLanguage(null)).toEqual({ lang: null, pref: null })
  })

  it('before the studio has said anything, follows the OS locale', () => {
    expect(shellLang(null, 'ko-KR')).toBe('ko')
    expect(shellLang(null, 'en-GB')).toBe('en')
    expect(shellLang(null, 'xx-YY')).toBe('en')
    expect(shellLang('en', 'ko-KR')).toBe('en')
  })

  it('has every English string in Korean', () => {
    expect(Object.keys(shellText('ko')).sort()).toEqual(Object.keys(shellText('en')).sort())
    expect(shellText('ko').crashTitle).not.toBe(shellText('en').crashTitle)
  })

  it('asks before closing while a recording runs, in both languages', () => {
    expect(shellText('en')).toMatchObject({ recordingRunning: 'A recording is running. Stop and save it?', stopAndSave: 'Stop and save', keepRecording: 'Keep recording' })
    expect(shellText('ko')).toMatchObject({ recordingRunning: '녹화 중이에요. 멈추고 저장할까요?', stopAndSave: '멈추고 저장', keepRecording: '계속 녹화' })
  })
})

describe('file pickers in Korean', () => {
  it('titles each dialog in the language the studio asked in', () => {
    expect(dialogPlan({ kind: 'openProject', lang: 'ko' })).toMatchObject({ options: { title: '프로젝트 열기' } })
    const media = dialogPlan({ kind: 'importMedia', lang: 'ko' })
    expect(media).toMatchObject({ options: { title: '미디어 가져오기' } })
    expect(media?.type === 'open' && media.options.filters?.map((f) => f.name)).toEqual(['영상, 오디오, 이미지', '모든 파일'])
    expect(dialogPlan({ kind: 'renderTo', lang: 'ko' })).toMatchObject({ options: { title: '영상 내보내기', filters: [{ name: 'MP4 영상' }] } })
  })

  it('an unknown language is English', () => {
    expect(dialogPlan({ kind: 'openProject', lang: 'xx' })).toMatchObject({ options: { title: 'Open project' } })
  })
})

describe("the recording bar's language", () => {
  it("main passes each of the studio's language changes on to the recorder window", async () => {
    const { readFileSync } = await import('node:fs')
    const { fileURLToPath } = await import('node:url')
    const read = (f: string) => readFileSync(fileURLToPath(new URL(f, import.meta.url)), 'utf8')
    expect(read('../src/main.ts')).toMatch(/ipcMain\.on\(LANGUAGE_CHANNEL[\s\S]*?recorder\?\.language\(/)
    expect(read('../src/recorder.ts')).toContain('rec.webContents.send(RECORDER_LANGUAGE_CHANNEL, pref)')
  })
})
