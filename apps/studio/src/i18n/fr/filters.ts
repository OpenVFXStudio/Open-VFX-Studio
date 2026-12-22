// French: one colour only, and motion blur in transitions (filters.ts).
import type { Partly } from '../waiting'
import type { filtersEn } from '../filters'

export const filtersFr: Partly<typeof filtersEn> = {
  oneColour: {
    title: 'Une seule couleur',
    hint: 'Les réglages de couleur ne touchent que ce qui est proche de la couleur choisie.',
    pickWhy: 'Cliquez dans l’image sur la couleur à modifier',
    pickHint: 'Cliquez sur la couleur à modifier. Échap pour arrêter.',
    colour: 'Couleur choisie',
    invertWhy: 'Modifie tout sauf cette couleur',
    show: 'Afficher',
    showWhy: 'Montre ce qui est sélectionné, dans l’aperçu seulement',
    next: 'Modifiez maintenant la couleur.',
  },
  motionBlur: 'Flou de mouvement',
}
