// French: the project's size and frame rate (project.ts).
import type { Partly } from '../waiting'
import type { projectEn } from '../project'

export const projectFr: Partly<typeof projectEn> = {
  openFolder: 'Ouvrir le dossier',
  size: 'Taille',
  shapes: { '16:9': 'Paysage', '9:16': 'Vertical (Shorts, Reels)', '1:1': 'Carré', '4:5': 'Portrait (Instagram)', '21:9': 'Large, comme au cinéma' },
  width: 'Largeur en pixels',
  height: 'Hauteur en pixels',
  apply: 'Appliquer',
  range: 'Des nombres entiers de 16 à 8192.',
  frameRate: 'Cadence',
  fps: (n) => `${n} fps`,
  rateFixed: 'Seulement quand la timeline est vide.',
}
