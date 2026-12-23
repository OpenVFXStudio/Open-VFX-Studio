// Why OVS wants the microphone, the camera and the computer's sound, as macOS shows it when it asks for them (it has words
// of its own for the screen). build.mjs writes them to build/lproj, which electron-builder.yml puts into the Mac app; there
// they stand in English too, for any language OVS does not have.
import { LANGS, wordsBy, type Lang } from './words/index.js'

const EN = {
  microphone: 'OVS records your voice when you start a recording with the microphone.',
  camera: 'OVS shows and records your camera when you turn it on for a recording.',
  sound: 'OVS records the sound of this Mac when you turn it on for a recording.',
}
const KO: typeof EN = {
  microphone: '마이크를 켜고 녹화나 녹음을 시작하면 목소리를 담아요.',
  camera: '녹화할 때 카메라를 켜면 카메라 화면을 보여 주고 담아요.',
  sound: '녹화할 때 컴퓨터 소리를 켜면 이 Mac의 소리를 담아요.',
}
export type PermissionWords = typeof EN
export const permissionWords = wordsBy('permissions', EN, KO)

/** macOS's folder for each language, as Electron's own are named. */
export const LPROJ: Record<Lang, string> = { en: 'en', ko: 'ko', ja: 'ja', 'zh-Hans': 'zh_CN', 'zh-Hant': 'zh_TW', es: 'es', 'pt-BR': 'pt_BR', fr: 'fr', de: 'de' }

const quoted = (s: string) => `"${s.replace(/[\\"]/g, '\\$&')}"`

/** The files, by their place in the app's resources. */
export const permissionFiles = (): Record<string, string> =>
  Object.fromEntries(
    LANGS.map((l) => {
      const w = permissionWords(l)
      const lines = [['NSMicrophoneUsageDescription', w.microphone], ['NSCameraUsageDescription', w.camera], ['NSAudioCaptureUsageDescription', w.sound]]
      return [`${LPROJ[l]}.lproj/InfoPlist.strings`, lines.map(([k, v]) => `"${k}" = ${quoted(v!)};\n`).join('')]
    }),
  )
