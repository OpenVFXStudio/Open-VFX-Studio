import { describe, expect, it } from 'vitest'
import { installerNsh, LCID } from '../src/installerWords.js'
import { LANGS } from '../src/words/index.js'

describe("the installer's own words", () => {
  const nsh = installerNsh()
  it('has the question in every language, English when it is none of them', () => {
    const lines = nsh.split('\n').map((l) => l.trim())
    expect(lines.slice(1, 3)).toEqual(['!macro ovsAskDeleteModels VAR', 'StrCpy ${VAR} "Also delete the AI models Open VFX Studio downloaded?"'])
    for (const l of LANGS.filter((x) => x !== 'en')) {
      expect(LCID[l], `${l}: Windows' number for it`).toBeGreaterThan(1000)
      expect(lines).toContain(`\${if} $LANGUAGE == ${LCID[l]}`)
    }
    expect(lines).toContain('StrCpy ${VAR} "Open VFX Studio가 내려받은 AI 모델도 삭제할까요?"')
  })
  it('says what stayed, in every language too', () => {
    const macro = nsh.slice(nsh.indexOf('!macro ovsSayModelsStayed VAR'))
    expect(macro).toContain('StrCpy ${VAR} "These were not deleted:"')
    expect(macro).toContain('StrCpy ${VAR} "지우지 않은 것:"')
    expect(macro.match(/\$\{if\} \$LANGUAGE/g)).toHaveLength(LANGS.length - 1)
  })
})
