// French: the Noise section of the Sound tab (noise.ts).
import type { Partly } from '../waiting'
import type { noiseEn, noiseJobsEn } from '../noise'

export const noiseFr: Partly<typeof noiseEn> = {
  title: 'Bruit',
  remove: 'Retirer le bruit',
  removeHint: 'Garde les voix et retire le reste : circulation, vent, clavier, foule.',
  notCleaned: 'Une partie de ce clip n’est pas encore nettoyée : vous y entendez le son d’origine.',
  exportNotCleaned: 'Un clip n’est pas encore nettoyé en entier. Cliquez sur « Retirer le bruit » dans son onglet Son, ou réinitialisez ses outils contre le bruit.',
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

export const noiseJobsFr: Partly<typeof noiseJobsEn> = { 'clean-sound': (s) => `Débruitage : ${s}` }
