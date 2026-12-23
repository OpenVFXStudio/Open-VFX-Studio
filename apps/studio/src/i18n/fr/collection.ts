// French: the public model collection in the library (collection.ts).
import { formatsOf } from '../intl'
import type { collectionEn } from '../collection'

const f = formatsOf('fr')

export const collectionFr: typeof collectionEn = {
  collection: {
    cap: { 'clean-sound': 'Débruitage', 'track-points': 'Suivi de points', 'remove-object': 'Effacement d’objets', 'upscale-video': 'Agrandissement de vidéos', 'frames-between': 'Ralenti fluide' },
    ask: { 'clean-sound': 'retire le bruit autour des voix', 'track-points': 'suit des points dans une vidéo', 'remove-object': 'efface des objets d’une vidéo', 'upscale-video': 'redessine des vidéos en plus grand', 'frames-between': 'dessine les images entre deux images' },
    untried: 'Pas encore essayé sur ce type de PC.',
    tried: (work, card, date) => `Essayé : ${work} (${card}, ${date})`,
    triedTook: (work, seconds, card, date) => `Essayé : ${work}, ${seconds} s (${card}, ${date})`,
    elsewhere: 'Essayé seulement sur un autre type de PC.',
    withdrawn: (why) => `Retiré par OVS : ${why}`,
    newer: 'Une version plus récente est disponible.',
    update: 'Mettre à jour',
    page: 'Page du modèle',
    askTitle: 'Installer un modèle jamais essayé sur ce type de PC ?',
    askBody: (name) => `${name} est prévu pour les PC comme celui-ci, mais personne ne l’a encore essayé sur l’un d’eux. S’il ne fonctionne pas, supprimez-le : rien d’autre ne change.`,
    install: 'Installer',
    cancel: 'Annuler',
    agentAsks: (client, name, size) => `${client} veut installer ${name} (${size}). Personne ne l’a encore essayé sur ce type de PC.`,
    list: (date) => `Liste du ${date}`,
    leftOut: (n) =>
      f.count(n, {
        one: 'Un autre modèle demande une version plus récente d’Open VFX Studio.',
        other: `${f.num(n)} autres modèles demandent une version plus récente d’Open VFX Studio.`,
      }),
    needsNewer: 'Les nouveaux modèles demandent une version plus récente d’Open VFX Studio. Ceux de cette liste continuent de fonctionner.',
    refused: {
      Withdrawn: 'OVS a retiré ce modèle : il ne peut plus être installé.',
      NotTried: 'Personne n’a encore essayé ce modèle sur ce type de PC.',
      NoUpdate: 'Ce modèle est à jour.',
      RegistryUnavailable: 'La liste n’a pas pu être mise à jour. La précédente est conservée.',
    },
  },
}
