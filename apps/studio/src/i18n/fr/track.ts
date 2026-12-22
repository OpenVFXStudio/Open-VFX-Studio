// French: Steady and Follow, their refusals and their jobs (track.ts).
import type { Partly } from '../waiting'
import type { trackEn, trackErrorsEn, trackJobsEn } from '../track'

export const trackFr: Partly<typeof trackEn> = {
  steady: {
    title: 'Stabilisation',
    hint: 'Retire les tremblements d’un plan filmé à la main.',
    go: 'Stabiliser',
    amount: 'Intensité',
    remove: 'Retirer',
    measuring: (percent) => `Mesure des tremblements : ${percent}`,
    cancel: 'Annuler',
    zoom: (percent) => `Image agrandie de ${percent} pour cacher les bords.`,
    preparing: 'Stabilisation…',
    shownUnsteady: 'Aperçu non stabilisé',
    shownUnsteadyWhy: 'L’aperçu stabilisé n’a pas pu être créé. L’export, lui, sera stabilisé.',
  },
  follow: {
    title: 'Suivi',
    hint: 'Accroche cet élément à ce qui bouge dans la vidéo en dessous.',
    object: 'Suivre un objet',
    area: 'Suivre une zone',
    also: 'Aussi',
    size: 'Taille',
    turn: 'Rotation',
    why: {
      object: 'Vos modèles le trouvent et le suivent, même s’il a été caché un moment',
      area: 'Suit les détails d’un endroit, sans modèle',
      size: 'Grandit et rétrécit avec ce qui est suivi',
      turn: 'Tourne avec ce qui est suivi',
    },
    point: 'Tracez un cadre autour, ou cliquez dessus.',
    following: (percent) => `Suivi en cours : ${percent}`,
    done: 'Le suivi est en place.',
    keptUpTo: (time) => `Suivi perdu à ${time}. Ce qui précède est gardé.`,
    keptFrom: (time) => `Rien n’a été trouvé avant ${time}. La suite est gardée.`,
    keptBetween: (from, to) => `Trouvé seulement de ${from} à ${to}. Cette partie est gardée.`,
    objectFinds: '« Suivre un objet » sait retrouver ce qui a été perdu.',
    notDone: 'Le suivi n’a pas fonctionné. Choisissez un autre endroit ou un autre moment.',
    failed: {
      NothingToHold: 'Il y a trop peu de détails à cet endroit. Choisissez-en un avec un bord net, ou utilisez « Suivre un objet ».',
      ObjectNotFollowed: 'Le modèle ne l’a pas trouvé. Choisissez un moment où on le voit bien.',
      LostAtOnce: 'Suivi perdu dès l’image suivante. Sélectionnez-en une plus grande partie.',
      NotThere: 'Le clip a été modifié entre-temps. Relancez le suivi.',
    },
  },
}

export const trackErrorsFr: Partly<typeof trackErrorsEn> = {
  NotThere: 'Il n’y a pas de vidéo en dessous à ce moment. Placez la tête de lecture là où les deux sont visibles.',
  TooLongToFollow: 'C’est trop long à suivre en une fois. Raccourcissez d’abord le clip à deux minutes ou moins.',
}

export const trackJobsFr: Partly<typeof trackJobsEn> = {
  steady: (s) => `Stabilisation : ${s}`,
  follow: (s) => `Suivi : ${s}`,
  'steady-preview': (s) => `Préparation pour la lecture : ${s}`,
}
