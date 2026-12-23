// The opening's page can say a few words to the shell and hear two; nothing else.
import { contextBridge, ipcRenderer } from 'electron'
import { OPENING_BACK, OPENING_ON_PLACE, OPENING_SAID, OPENING_THROUGH } from './channels.js'
import type { Picture, Said } from './opening.js'

contextBridge.exposeInMainWorld('opening', {
  say: (s: Said): void => ipcRenderer.send(OPENING_SAID, s),
  onPlace: (on: boolean): void => ipcRenderer.send(OPENING_ON_PLACE, on),
  onBack: (then: (p: Picture | null) => void): void => void ipcRenderer.once(OPENING_BACK, (_e, p: Picture | null) => then(p)),
  onThrough: (then: () => void): void => void ipcRenderer.once(OPENING_THROUGH, () => then()),
})
