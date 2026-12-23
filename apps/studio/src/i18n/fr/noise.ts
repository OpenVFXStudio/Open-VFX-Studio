// French: the Noise section of the Sound tab (noise.ts).
import type { noiseEn, noiseJobsEn } from '../noise'
import type { saidEn } from '../said'
import type { voiceEn } from '../voice'

export const noiseFr: typeof noiseEn = {
  title: 'Bruit',
  remove: 'Retirer le bruit',
  removeHint: 'Garde les voix et retire le reste : circulation, vent, clavier, foule.',
  notCleaned: 'Une partie de ce clip n’est pas encore nettoyée : vous y entendez le son d’origine.',
  exportNotCleaned: 'Un clip n’est pas encore nettoyé en entier. Cliquez sur « Retirer le bruit » dans l’onglet Son, ou réinitialisez ses outils contre le bruit.',
  keep: 'Voix à garder',
  everyVoice: 'Toutes les voix',
  mainVoice: 'Voix principale',
  redo: 'Refaire',
  redoHint: (model) => `Nettoyé avec un autre modèle. Refaire avec ${model}`,
  onTrackHint: 'Retire de la même façon le bruit de tous les clips de cette piste',
  humHint: 'Pour un bruit constant : ronflement et souffle.',
  unsteady: 'Le bruit de ce clip va et vient. Utilisez plutôt « Retirer le bruit ».',
  before: 'Avant',
  beforeHint: 'Lit le clip sans les outils contre le bruit, jusqu’au prochain clic',
}

export const noiseJobsFr: typeof noiseJobsEn = { 'clean-sound': (s) => `Débruitage : ${s}` }

/** voice.ts: a voice recorded while the timeline plays. */
export const voiceFr: typeof voiceEn = {
  record: 'Capturer la voix',
  which: 'Choisir le micro',
  silent: 'La vidéo est lue sans le son pendant que vous parlez.',
  micGone: 'Le microphone a été débranché. Ce que vous avez dit est gardé.',
}

/** said.ts: the search in what is said. */
export const saidFr: typeof saidEn = {
  title: 'Paroles',
  play: 'Lire cette partie',
  stop: 'Arrêter',
  noFile: 'Aucun fichier de ce nom',
  unheard: (n) => (n < 2 ? `${n} fichier pas encore écouté` : `${n} fichiers pas encore écoutés`),
  listen: 'Trouver les paroles',
  listening: (n) => (n < 2 ? `Écoute de ${n} fichier…` : `Écoute de ${n} fichiers…`),
}
