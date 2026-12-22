// French: the word being said in a caption (spoken.ts).
import type { Partly } from '../waiting'
import { formatsOf } from '../intl'
import type { spokenEn } from '../spoken'

const f = formatsOf('fr')

export const spokenFr: Partly<typeof spokenEn> = {
  title: 'Mot prononcé',
  shows: 'Mise en valeur',
  ways: { none: 'Aucune', color: 'Couleur', box: 'Fond', size: 'Taille' },
  color: 'Couleur',
  reveal: 'Mot par mot',
  presets: { lit: 'Mot coloré', wordBox: 'Mot sur fond', pop: 'Mot agrandi' },
  missing: (lines) => `${f.num(lines)} ${f.count(lines, { one: 'ligne', other: 'lignes' })} sans minutage des mots.`,
  even: 'Répartir les mots',
  evenHint: 'Selon la longueur de chaque mot',
  sound: 'D’après le son',
  soundHint: (model) => `${model} écoute et repère quand chaque mot est dit`,
  edit: 'Minutage des mots',
}
