// French: OVS's own effect pages and text templates (own.ts).
import type { Partly } from '../waiting'
import type { ownEn } from '../own'

export const ownFr: Partly<typeof ownEn> = {
  effects: {
    'chromatic-aberration': {
      title: 'Aberration chromatique',
      about: 'Écarte le rouge et le bleu selon un angle (0 degré : à droite, 90 : en bas), comme un objectif bon marché qui ne met pas toutes les couleurs au point au même endroit.',
      labels: { amount: 'Quantité (pixels)', angle: 'Angle (degrés, 0 = à droite, 90 = en bas)' },
    },
    'film-grain': {
      title: 'Grain argentique',
      about: 'Ajoute un bruit fin qui change à chaque image, comme le grain d’une vieille pellicule.',
      labels: { amount: 'Quantité', size: 'Taille du grain', mono: 'Grain noir et blanc' },
    },
    glitch: {
      title: 'Glitch',
      about: 'Découpe l’image en bandes et en pousse certaines sur le côté en séparant les couleurs, comme un signal brouillé.',
      labels: { strength: 'Intensité', blocks: 'Bandes', speed: 'Changements par seconde' },
    },
    vignette: {
      title: 'Vignettage',
      about: 'Assombrit ou teinte les coins de l’image pour que le regard reste au centre.',
      labels: { amount: 'Quantité', softness: 'Douceur', color: 'Couleur' },
    },
  },
  fields: { color: 'Couleur', accent: 'Accent', font: 'Police', size: 'Taille', inSec: 'Durée d’entrée', outSec: 'Durée de sortie', place: 'Position', boxColor: 'Couleur du fond' },
  texts: {
    'text-chapter': {
      title: 'Chapitre',
      fields: { label: 'Numéro', title: 'Titre', background: 'Fond' },
      props: { label: 'Partie 1', title: 'Comment tout a commencé' },
    },
    'text-headline': {
      title: 'Gros titre',
      fields: { title: 'Titre', sub: 'Ligne en dessous' },
      props: { title: 'L’idée principale', sub: 'Ce que ça change pour vous' },
    },
    'text-hook': {
      title: 'Accroche',
      fields: { text: 'Lignes', accent: 'Fond de la dernière ligne' },
      props: { text: 'Ce qu’on ne\nvous dit pas sur\nle montage vidéo' },
    },
    'text-lower-third': {
      title: 'Nom et fonction',
      fields: { name: 'Nom', role: 'Fonction', plate: 'Bandeau', plateColor: 'Couleur du bandeau' },
      props: { name: 'Camille Martin', role: 'Direction de la photographie' },
    },
    'text-plain': {
      title: 'Texte',
      fields: { text: 'Texte', box: 'Fond' },
      props: { text: 'Écrivez votre texte' },
    },
    'text-quote': {
      title: 'Citation',
      fields: { quote: 'Citation', author: 'Auteur', shade: 'Assombrir l’image' },
      props: { quote: 'La simplicité est la sophistication suprême.', author: 'Léonard de Vinci' },
    },
    'text-tag': {
      title: 'Lieu et heure',
      fields: { where: 'Lieu', when: 'Heure', pin: 'Repère' },
      props: { where: 'Lyon, France', when: '7 h 40' },
    },
  },
}
