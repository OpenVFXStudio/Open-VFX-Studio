// On a Mac the computer is called a Mac, in every language, by one function; on Windows and Linux nothing changes.
import { describe, expect, it } from 'vitest'
import { forComputer } from '../src/i18n/computer'
import { MESSAGES, type Lang } from '../src/i18n/prefs'
import { keyLabel } from '../src/timeline/commands'

const strings = (v: unknown, path = ''): [string, string][] =>
  typeof v === 'string' ? [[path, v]] : v && typeof v === 'object' ? Object.entries(v).flatMap(([k, x]) => strings(x, `${path}.${k}`)) : []

describe('the words for the computer', () => {
  it('are left alone on a PC', () => {
    expect(forComputer(MESSAGES.en, false)).toBe(MESSAGES.en)
  })

  it('say Mac on a Mac, in sentences with numbers too', () => {
    const m = forComputer(MESSAGES.en, true)
    expect(m.usage.group).toBe('This Mac')
    const why = (l: Lang) => Object.values(forComputer(MESSAGES[l], true).modelStore.because).map((f) => (typeof f === 'function' ? (f as (a: number, b: number) => string)(4, 21) : f)).join('\n')
    expect(why('en')).toMatch(/this Mac has/)
    // The Korean ending follows the sound of the word: PC는, but Mac은.
    expect(why('ko')).toMatch(/이 Mac은/)
    expect(why('ko')).not.toMatch(/PC|Mac는/)
  })

  it('name the keys a Mac has', () => {
    for (const l of Object.keys(MESSAGES) as Lang[]) {
      const m = forComputer(MESSAGES[l], true)
      expect(strings(m).filter(([, s]) => /\b(Ctrl|Strg|Alt)[+-]/.test(s)), l).toEqual([])
      expect(JSON.stringify(m), l).toContain('⌘')
      expect(JSON.stringify(m), l).toContain('⌥')
    }
  })

  it('keep a name a person gave', () => {
    const asked = forComputer(MESSAGES.en, true).modelStore.confirmBody('my PC model')
    expect(asked).toContain('my PC model runs its own Python code on this Mac')
  })

  it('leave no PC in any language but where another computer is meant', () => {
    expect(forComputer(MESSAGES.en, true).collection.elsewhere).toBe(MESSAGES.en.collection.elsewhere)
    for (const l of Object.keys(MESSAGES) as Lang[]) {
      const left = strings(forComputer(MESSAGES[l], true)).filter(([, s]) => /\bPC\b/.test(s))
      expect(left.filter(([p]) => !p.endsWith('.elsewhere')), l).toEqual([])
    }
  })
})

describe('the names macOS has for its own places', () => {
  const said = (l: Lang) => {
    const m = forComputer(MESSAGES[l], true)
    return { m, camera: m.recording.noPermission('camera'), mic: m.recording.noPermission('mic') }
  }
  // As System Settings writes them (its own files on macOS 27).
  const SETTINGS: Record<Lang, [string, string, string]> = {
    en: ['System Settings › Privacy & Security › Camera', 'System Settings › Privacy & Security › Microphone', "the Mac's keychain"],
    ko: ['시스템 설정 › 개인정보 보호 및 보안 › 카메라', '시스템 설정 › 개인정보 보호 및 보안 › 마이크', 'Mac의 키체인'],
    ja: ['システム設定 › プライバシーとセキュリティ › カメラ', 'システム設定 › プライバシーとセキュリティ › マイク', 'Mac のキーチェーン'],
    'zh-Hans': ['系统设置 › 隐私与安全 › 摄像头', '系统设置 › 隐私与安全 › 麦克风', 'Mac 的钥匙串'],
    'zh-Hant': ['「系統設定」›「隱私權與安全性」›「相機」', '「系統設定」›「隱私權與安全性」›「麥克風」', 'Mac 的鑰匙圈'],
    es: ['Ajustes del Sistema › Privacidad y seguridad › Cámara', 'Ajustes del Sistema › Privacidad y seguridad › Micrófono', 'el llavero del Mac'],
    'pt-BR': ['Ajustes do Sistema › Privacidade e Segurança › Câmera', 'Ajustes do Sistema › Privacidade e Segurança › Microfone', 'nas chaves do Mac'],
    fr: ['Réglages Système › Confidentialité et sécurité › Caméra', 'Réglages Système › Confidentialité et sécurité › Micro.', 'le trousseau du Mac'],
    de: ['Systemeinstellungen unter Datenschutz & Sicherheit › Kamera', 'Systemeinstellungen unter Datenschutz & Sicherheit › Mikrofon', 'im Schlüsselbund des Mac'],
  }
  it('are used for the camera, the microphone and kept sign-ins', () => {
    for (const l of Object.keys(MESSAGES) as Lang[]) {
      const { m, camera, mic } = said(l)
      const [cam, micro, keychain] = SETTINGS[l]
      expect(camera, l).toContain(cam)
      expect(mic, l).toContain(micro)
      for (const kept of [m.accounts.why, m.accounts.errors.Keychain, m.accounts.signInErrors.Keychain, m.accounts.refusal.keychain]) expect(kept, l).toContain(keychain)
    }
  })

  it('leave no Windows but in what only Windows can say', () => {
    for (const l of Object.keys(MESSAGES) as Lang[]) {
      const { m, camera, mic } = said(l)
      const left = strings(m).filter(([p, s]) => /Windows/.test(s) && !p.endsWith('.NoEncoder'))
      expect(left, l).toEqual([])
      expect(camera + mic, l).not.toContain('Windows')
    }
  })

  it('keep a name a person gave', () => {
    expect(forComputer(MESSAGES.en, true).modelStore.confirmBody('Windows sounds')).toContain('Windows sounds runs')
  })

  it('say where the screen is allowed, in every language', () => {
    const PAGE: Record<Lang, string> = {
      en: 'Screen & System Audio Recording',
      ko: '화면 및 시스템 오디오 녹음',
      ja: '画面収録とシステムオーディオ録音',
      'zh-Hans': '录屏与系统录音',
      'zh-Hant': '螢幕與系統錄音',
      es: 'Grabación de pantalla y del audio del sistema',
      'pt-BR': 'Gravação do Áudio do Sistema e da Tela',
      fr: 'Enregistrement de l’écran et des sons du système',
      de: 'Aufnahme von Bildschirm & Systemaudio',
    }
    for (const l of Object.keys(MESSAGES) as Lang[]) expect(said(l).m.recording.noScreenPermission, l).toContain(PAGE[l])
  })
})

describe('keys as they are written', () => {
  it('on a Mac and elsewhere', () => {
    expect([keyLabel('mod+enter', false), keyLabel('mod+enter', true)]).toEqual(['Ctrl+Enter', '⌘Enter'])
    expect([keyLabel('shift+delete', false), keyLabel('shift+delete', true)]).toEqual(['Shift+Del', '⇧⌫'])
  })
})
