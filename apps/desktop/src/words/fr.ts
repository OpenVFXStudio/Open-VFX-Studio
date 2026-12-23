// French: the shell's own words. Terms and style: docs/i18n/fr.md (Open-VFX-Studio-dev). `closing` says the same as the
// studio's (apps/studio/src/i18n/fr/alerts.ts): change both.
import { formatsOf } from '../../../studio/src/i18n/intl.js'
import type { ShellWords } from './index.js'

const f = formatsOf('fr')

export const fr: ShellWords = {
  dialogs: {
    newProject: 'Nouveau projet : choisissez un dossier vide',
    openProject: 'Ouvrir un projet',
    importMedia: 'Importer des médias',
    findMedia: 'Où se trouve le fichier maintenant',
    addonFile: 'Ajouter un fichier LoRA',
    addonFilter: 'Fichiers LoRA (.safetensors)',
    subtitleFile: 'Importer des sous-titres',
    subtitlesTo: 'Enregistrer en sous-titres',
    subtitleFilter: 'Sous-titres (.srt, .vtt)',
    lutFile: 'Ajouter une LUT',
    modelsFolder: 'Dossier des modèles',
    lutFilter: 'Fichiers LUT (.cube)',
    mediaFilter: 'Vidéos, sons et images',
    allFiles: 'Tous les fichiers',
    renderVideo: 'Exporter la vidéo',
    mp4Filter: 'Vidéo MP4',
    importStyle: 'Importer un style',
    exportStyle: 'Exporter le style',
    styleFilter: 'Styles OVS (.ovsstyle)',
    crashTitle: 'Open VFX Studio ne cesse de se fermer de façon inattendue',
    crashDetail: 'Son noyau s’est arrêté plusieurs fois en une minute et n’a pas été relancé. Votre travail est enregistré. Les rapports d’erreur sont conservés sur cet ordinateur.',
    showCrashReports: 'Rapports d’erreur',
    quit: 'Quitter',
    coreFailed: 'OVS n’a pas pu démarrer son noyau',
    recordingRunning: 'Une capture est en cours. L’arrêter et l’enregistrer ?',
    stopAndSave: 'Arrêter et enregistrer',
    keepRecording: 'Continuer',
    updateUnfinished: 'La mise à jour n’a pas abouti',
    updateUnfinishedDetail: 'OVS est toujours en version {version} et fonctionne comme avant.',
    tryAgain: 'Réessayer',
    later: 'Plus tard',
  },
  closing: {
    ask: { close: 'Travail en cours. Fermer quand même ?', update: 'Travail en cours. Mettre à jour quand même ?' },
    keep: 'Continuer',
    whenDone: { close: 'Fermer à la fin', update: 'Mettre à jour à la fin' },
    now: { close: 'Fermer maintenant', update: 'Mettre à jour maintenant' },
    waiting: 'en attente',
    working: 'en cours',
    lost: { close: 'Avancement perdu si vous fermez', update: 'Avancement perdu si vous mettez à jour' },
    more: (n) => `et ${f.num(n)} de plus`,
    unsaved: 'Modifications non enregistrées',
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s} s`
      const min = Math.round(s / 60)
      return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ''}`
    },
    renderDone: 'Export terminé',
    renderDoneBody: (length, took) => (length ? `Durée ${length} · fait en ${took}` : `Fait en ${took}`),
    renderFailed: 'Échec de l’export',
    installDone: 'Installation terminée',
    installDoneBody: (took) => `Prêt à l’emploi · fait en ${took}`,
    installFailed: 'Échec de l’installation',
    counts: (made, failed) => f.list([made ? `${f.num(made)} ${f.count(made, { one: 'création terminée', other: 'créations terminées' })}` : '', failed ? `${f.num(failed)} en échec` : ''].filter(Boolean)),
    andMore: (names, n) => `${names} et ${f.num(n)} de plus`,
    agentDone: 'L’agent a terminé',
    agentFailed: 'L’agent s’est arrêté sur une erreur',
    agentAsks: 'L’agent attend votre réponse',
    answer: 'Répondez-lui dans OVS.',
    test: 'Les notifications fonctionnent',
    testBody: 'OVS vous prévient ici quand un travail est terminé.',
    disk: 'Le disque est plein.',
    memory: 'La carte graphique n’a plus assez de mémoire.',
    network: 'La connexion à Internet a échoué.',
    why: 'Ouvrez OVS pour voir pourquoi.',
    showInFolder: 'Ouvrir le dossier',
  },
  installer: {
    deleteModels: 'Supprimer aussi les modèles d’IA téléchargés par Open VFX Studio, et leur Python ?',
    deleteMade: 'Supprimer aussi les extensions ajoutées depuis vos propres fichiers et ce que votre agent a créé pour des modèles ? Il sera impossible de les retélécharger.',
    modelsStayed: 'Ceci n’a pas été supprimé :',
  },
}
