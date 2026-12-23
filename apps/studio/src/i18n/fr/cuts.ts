// French: transitions and fades (cuts.ts).
import { formatsOf } from '../intl'
import type { cutsEn } from '../cuts'

const f = formatsOf('fr')
const n = (v: number, one: string, many: string): string => `${f.num(v)} ${f.count(v, { one, other: many })}`

export const cutsFr: typeof cutsEn = {
  describeHint: 'Décrivez-la à l’agent',
  title: 'Transitions',
  rail: 'Transitions',
  one: 'Transition',
  soundOne: 'Fondu enchaîné audio',
  fades: 'Fondus',
  kinds: { dissolve: 'Fondu enchaîné', dip: 'Fondu par couleur', push: 'Poussée', wipe: 'Volet', zoom: 'Zoom', whip: 'Filé' },
  about: {
    dissolve: 'Une image se fond dans la suivante',
    dip: 'Passe par une couleur, puis à l’image suivante',
    push: 'L’image suivante pousse celle-ci hors du cadre',
    wipe: 'Un bord découvre l’image suivante',
    zoom: 'Fonce vers l’avant, puis ressort dans l’image suivante',
    whip: 'Un mouvement rapide et flou vers l’image suivante',
  },
  settings: { color: 'Couleur', direction: 'Direction', softness: 'Douceur', amount: 'Intensité', blur: 'Flou' },
  directions: { left: 'Gauche', right: 'Droite', up: 'Haut', down: 'Bas', 'up-left': 'Haut gauche', 'up-right': 'Haut droite', 'down-left': 'Bas gauche', 'down-right': 'Bas droite' },
  kind: 'Type',
  length: 'Durée',
  seconds: 's',
  place: 'Position',
  align: { end: 'Avant', center: 'Centre', start: 'Après' },
  sound: 'Fondu enchaîné du son',
  fadeIn: 'Entrée',
  fadeOut: 'Sortie',
  fadeTag: (dir, time) => `${dir === 'in' ? 'Fondu d’entrée' : 'Fondu de sortie'} ${time}`,
  remove: 'Supprimer la transition',
  several: (count) => `${n(count, 'transition sélectionnée', 'transitions sélectionnées')} : un changement s’applique à toutes`,
  between: (from, to) => `${from} → ${to}`,
  shortened: (time) => `Les clips ne laissent de la place que pour ${time}.`,
  heldBoth: (a, b) => `Plus d’images au-delà de la coupe : les clips restent figés ${a} s et ${b} s.`,
  heldFrom: (a) => `Plus d’images après le premier clip : il reste figé ${a} s.`,
  heldTo: (b) => `Plus d’images avant le deuxième clip : il reste figé ${b} s.`,
  holds: (still, of) =>
    of === 1
      ? 'Un clip n’a plus d’images au-delà de la coupe : l’image du bord reste figée. Raccourcissez-le pour lui en laisser.'
      : `À ${n(still, 'coupe', 'coupes')} sur ${f.num(of)}, un clip n’a plus d’images : celle du bord reste figée.`,
  notOnScenes: 'Cette transition ne marche pas avec les scènes : ici, c’est un fondu enchaîné.',
  noCut: 'Pas de coupe ici. Une transition demande deux clips qui se touchent.',
  locked: 'Cette piste est verrouillée. Déverrouillez-la pour changer ses transitions.',
  menu: 'Actions pour cette coupe',
  asDefault: 'Utiliser par défaut',
  isDefault: 'Par défaut',
  openSettings: 'Réglages',
  hint: 'Faites-en glisser une sur une coupe de la timeline',
  addTo: (count) => (count === 1 ? 'Ajouter à la coupe' : `Ajouter aux ${f.num(count)} coupes sélectionnées`),
  add: (name) => `Ajouter : ${name}`,
  pages: 'Créées pour vous',
  describe: 'Créer avec l’agent',
  example: 'Ex. : se déchire comme du papier',
  describeDraft: (times) => `Créer une nouvelle page de transition et la placer sur la coupe à ${times} : `,
  edit: { transition: 'Transition', transitionOff: 'Supprimer la transition', fade: 'Fondu' },
}
