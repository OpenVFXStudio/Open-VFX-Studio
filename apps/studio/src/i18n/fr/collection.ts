// French: the public model collection in the library (collection.ts).
import { formatsOf } from '../intl'
import type { collectionEn } from '../collection'

const f = formatsOf('fr')

export const collectionFr: typeof collectionEn = {
  collection: {
    cap: { 'clean-sound': 'Débruitage', 'track-points': 'Suivi de points', 'remove-object': 'Effacement d’objets', 'frames-between': 'Ralenti fluide' },
    ask: { 'clean-sound': 'retire le bruit autour des voix', 'track-points': 'suit des points dans une vidéo', 'remove-object': 'efface des objets d’une vidéo', 'frames-between': 'dessine les images entre deux images' },
    tried: (work, card, date) => `Essayé : ${work} (${card}, ${date})`,
    triedTook: (work, seconds, card, date) => `Essayé : ${work}, ${seconds} s (${card}, ${date})`,
    needs: (size) => `Demande ${size} de mémoire GPU`,
    forThisPc: 'Pour ce PC',
    withdrawn: (why) => `Retiré par OVS : ${why}`,
    newer: 'Une version plus récente est disponible.',
    updates: 'Mises à jour des modèles',
    hasNew: (name) => `${name} : une nouvelle version est disponible.`,
    haveNew: (n) => `${n} modèles ont une nouvelle version.`,
    updateAll: 'Tout mettre à jour',
    update: 'Mettre à jour',
    page: 'Page du modèle',
    install: 'Installer',
    testAsk: (name) => `${name} est installé. Le tester sur ce PC ?`,
    test: 'Tester',
    notNow: 'Pas maintenant',
    testing: 'Test du modèle',
    works: (name) => `${name} fonctionne sur ce PC.`,
    testFailed: (name) => `${name} n’a pas fonctionné sur ce PC.`,
    fix: 'Réparer avec l’agent',
    fixText: (name, why) => `Le modèle ${name} ne fonctionne pas sur ce PC. Faites-le fonctionner ici. Message du test : ${why}`,
    close: 'Fermer',
    list: (date) => `Liste du ${date}`,
    leftOut: (n) =>
      f.count(n, {
        one: 'Un autre modèle demande une version plus récente d’Open VFX Studio.',
        other: `${f.num(n)} autres modèles demandent une version plus récente d’Open VFX Studio.`,
      }),
    needsNewer: 'Les nouveaux modèles demandent une version plus récente d’Open VFX Studio. Ceux de cette liste continuent de fonctionner.',
    refused: {
      Withdrawn: 'OVS a retiré ce modèle : il ne peut plus être installé.',
      NoUpdate: 'Ce modèle est à jour.',
      RegistryUnavailable: 'La liste n’a pas pu être mise à jour. La précédente est conservée.',
    },
  },
}
