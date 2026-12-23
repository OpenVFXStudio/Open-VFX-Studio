// French: the Noise section of the Sound tab (noise.ts).
import type { noiseEn, noiseJobsEn } from '../noise'
import type { pausesEn } from '../pauses'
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

/** pauses.ts: the list of pauses and ums. */
export const pausesFr: typeof pausesEn = {
  title: 'Pauses et euh',
  where: 'Où',
  all: 'Toute la timeline',
  clips: 'Clips choisis',
  what: 'Quoi',
  pauses: 'Pauses',
  ums: 'Euh',
  atLeast: 'Au moins',
  breath: 'Souffle gardé',
  unit: 's',
  every: 'Tout cocher',
  ticked: (n, time) => `${n} ${n < 2 ? 'cochée' : 'cochées'} · ${time}`,
  nothing: 'Rien de coché',
  pause: 'Pause',
  pauseAt: (at, time) => `Pause à ${at}, ${time}`,
  um: (word, at) => `«\u00a0${word}\u00a0» à ${at}`,
  play: (name) => `Lire\u00a0: ${name}`,
  stop: (name) => `Arrêter\u00a0: ${name}`,
  noSound: 'Rien n’a de son ici.',
  silent: 'Personne ne parle ici.',
  none: 'Aucune pause aussi longue.',
  noUms: 'Aucun trouvé.',
  sounds: 'Sons',
  sound: 'Son',
  soundAt: (at, time) => `Son à ${at}, ${time}`,
  noSounds: 'Aucun trouvé.',
  missed: 'Il peut manquer des « euh ». Regardez aussi dans Sons.',
  soundsHint: 'Un son sans mot : un « euh », un souffle, un rire.',
  unheard: (n) => (n < 2 ? `${n} fichier où chercher les « euh »` : `${n} fichiers où chercher les « euh »`),
  listen: 'Trouver les « euh »',
  allBreath: 'Rien à couper\u00a0: le souffle a besoin de tout.',
  more: (n) => `et ${n} de plus`,
  language: 'Langue',
  words: 'Mots cherchés',
  wordsHint: 'Séparés par des virgules',
  reset: 'Réinitialiser',
  resetHint: 'Revenir aux premiers mots',
}
