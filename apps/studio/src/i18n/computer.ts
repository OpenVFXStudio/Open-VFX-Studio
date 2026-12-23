// What the computer, its keys and its system's own places are called: the dictionaries say PC, Ctrl, Alt and what Windows calls things; on a Mac they are a
// Mac, ⌘, ⌥ and what macOS calls them. One function for every language, so that no translation is written twice; how each ends a word after it is in ENDINGS.

/** Korean endings follow the sound before them: PC (피시) ends open, Mac (맥) closed. */
const ENDINGS: Record<string, string> = { 는: '은', 가: '이', 를: '을', 와: '과', 로: '으로', 예: '이에', 라: '이라' }
const PC = /\bPC(?![A-Za-z0-9_])([는가를와로예라])?/g

/** Where Windows keeps sign-ins and permissions, and what macOS calls those places (as its System Settings writes them). The longer part first. */
const PLACES: readonly (readonly [string, string])[] = [
  ['Windows Credential Manager', "the Mac's keychain"],
  ['Windows Settings › Privacy & security', 'System Settings › Privacy & Security'],
  ['Windows 자격 증명 관리자', 'Mac의 키체인'],
  ['Windows 설정 › 개인 정보 및 보안', '시스템 설정 › 개인정보 보호 및 보안'],
  ['Windows 설정', '시스템 설정'],
  ['Windows の資格情報マネージャー', 'Mac のキーチェーン'],
  ['Windows の「設定', '「システム設定'],
  ['Windows の設定', 'システム設定'],
  ['Windows 凭据管理器', 'Mac 的钥匙串'],
  ['Windows 设置 › 隐私和安全性 › 相机', '系统设置 › 隐私与安全 › 摄像头'],
  ['Windows 设置 › 隐私和安全性', '系统设置 › 隐私与安全'],
  ['Windows 認證管理員', 'Mac 的鑰匙圈'],
  [' Windows「設定」', '「系統設定」'],
  ['el Administrador de credenciales de Windows', 'el llavero del Mac'],
  ['Configuración de Windows', 'Ajustes del Sistema'],
  ['no Gerenciador de Credenciais do Windows', 'nas chaves do Mac'],
  ['Configurações do Windows › Privacidade e segurança', 'Ajustes do Sistema › Privacidade e Segurança'],
  ['le Gestionnaire d’informations d’identification de Windows', 'le trousseau du Mac'],
  ['Paramètres Windows › Confidentialité et sécurité › Microphone', 'Réglages Système › Confidentialité et sécurité › Micro'],
  ['Paramètres Windows', 'Réglages Système'],
  ['in der Windows-Anmeldeinformationsverwaltung', 'im Schlüsselbund des Mac'],
  ['Windows-Einstellungen unter Datenschutz und Sicherheit', 'Systemeinstellungen unter Datenschutz & Sicherheit'],
  ['Windows', 'macOS'],
]

const asMac = (s: string): string =>
  PLACES.reduce((said, [windows, mac]) => said.replaceAll(windows, mac), s)
    .replace(PC, (_, end?: string) => `Mac${end ? ENDINGS[end] : ''}`)
    .replace(/\b(Ctrl|Strg)\+/g, '⌘')
    .replace(/\bAlt([+-])/g, '⌥$1')

/** Stand for the PC and Windows in a name somebody gave (a model, a file) while the sentence around it is changed. */
const HELD = [
  ['PC', '\uE000'],
  ['Windows', '\uE001'],
] as const
const hold = (v: unknown): unknown => (typeof v === 'string' ? HELD.reduce((s, [word, mark]) => s.replaceAll(word, mark), v) : v)
const letGo = (said: string): string => HELD.reduce((s, [word, mark]) => s.replaceAll(mark, word), said)

/** Texts that mean another computer than this one: one elsewhere, and a Windows that came without its video parts. */
const OTHERS = new Set(['elsewhere', 'NoEncoder'])

export function forComputer<T>(words: T, mac: boolean): T {
  if (!mac) return words
  const walk = (v: unknown): unknown => {
    if (typeof v === 'string') return asMac(v)
    if (typeof v === 'function') {
      return (...args: unknown[]) => {
        const said: unknown = (v as (...a: unknown[]) => unknown)(...args.map(hold))
        return typeof said === 'string' ? letGo(asMac(said)) : said
      }
    }
    if (Array.isArray(v)) return v.map(walk)
    if (v && typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype) return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, OTHERS.has(k) ? x : walk(x)]))
    return v
  }
  return walk(words) as T
}
