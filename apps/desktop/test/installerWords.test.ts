import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { installerNsh, LCID } from '../src/installerWords.js'
import { LANGS } from '../src/words/index.js'

describe("the installer's own words", () => {
  const nsh = installerNsh()
  it('has the question in every language, English when it is none of them', () => {
    const lines = nsh.split('\n').map((l) => l.trim())
    expect(lines.slice(1, 3)).toEqual(['!macro ovsAskDeleteModels VAR', 'StrCpy ${VAR} "Also delete the AI models Open VFX Studio downloaded, and their Python?"'])
    for (const l of LANGS.filter((x) => x !== 'en')) {
      expect(LCID[l], `${l}: Windows' number for it`).toBeGreaterThan(1000)
      expect(lines).toContain(`\${if} $LANGUAGE == ${LCID[l]}`)
    }
    expect(lines).toContain('StrCpy ${VAR} "Open VFX Studio가 내려받은 AI 모델과 그 파이썬도 삭제할까요?"')
  })
  it('asks about what an agent made by itself, and Enter or a silent run deletes nothing', () => {
    const macro = nsh.slice(nsh.indexOf('!macro ovsAskDeleteMade VAR'))
    expect(macro).toContain('They cannot be downloaded again.')
    expect(macro).toContain('다시 내려받을 수 없어요.')
    const script = readFileSync(new URL('../installer.nsh', import.meta.url), 'utf8')
    const questions = script.split('\n').filter((l) => l.includes('MB_YESNO'))
    expect(questions).toHaveLength(2)
    for (const q of questions) expect(q).toMatch(/MB_DEFBUTTON2.*\/SD IDNO IDNO/)
    // The second one only after the models are gone, with its own switch.
    expect(script.indexOf('--delete')).toBeLessThan(script.indexOf('--made'))
    expect(script.indexOf('ovsAskDeleteMade')).toBeLessThan(script.indexOf('--made --delete'))
  })
  it('says what stayed, in every language too', () => {
    const macro = nsh.slice(nsh.indexOf('!macro ovsSayModelsStayed VAR'))
    expect(macro).toContain('StrCpy ${VAR} "These were not deleted:"')
    expect(macro).toContain('StrCpy ${VAR} "지우지 않은 것:"')
    expect(macro.match(/\$\{if\} \$LANGUAGE/g)).toHaveLength(LANGS.length - 1)
  })
})
