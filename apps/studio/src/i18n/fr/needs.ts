// French: the "Needs model" mark and its card (needs.ts).
import type { needsEn } from '../needs'

/** "un modèle qui …", inside a sentence. */
const inside = (kind: string) => kind.charAt(0).toLowerCase() + kind.slice(1)

export const needsFr: typeof needsEn = {
  mark: 'Modèle requis',
  markOf: (tool) => `${tool} : modèle requis`,
  title: (tool) => `${tool} : il faut un modèle`,
  // Each begins with "Un modèle qui": requestFind goes on with it after "il me faut".
  kind: {
    segment: 'Un modèle qui détoure ce qu’on lui désigne et suit ce contour.',
    'cut-out': 'Un modèle qui détoure les personnes dans une vidéo.',
    detect: 'Un modèle qui trouve des objets d’après des mots.',
    'remove-object': 'Un modèle qui efface un objet de l’image.',
    'upscale-video': 'Un modèle qui redessine une vidéo en plus grand et plus fin.',
    'frames-between': 'Un modèle qui dessine les images entre deux images.',
    'speech-to-text': 'Un modèle qui transcrit la parole.',
    depth: 'Un modèle qui crée une carte de profondeur.',
    pose: 'Un modèle qui trouve les articulations du corps.',
    'pose-whole-body': 'Un modèle qui trouve les points du corps, des mains et du visage.',
    'track-points': 'Un modèle qui suit des points dans une vidéo.',
    'clean-sound': 'Un modèle qui retire le bruit autour des voix.',
  },
  kindOther: 'Un modèle qui fait ce travail.',
  ask: 'Demander à l’agent',
  connect: 'Connecter un agent',
  library: 'Bibliothèque de modèles',
  close: 'Fermer',
  reading: 'Recherche dans la bibliothèque de modèles…',
  request: (name, id, job, tool, project) =>
    `Pour « ${tool} » dans le projet « ${project} », il me faut un modèle pour la tâche « ${job} ». La bibliothèque de modèles propose ${name} (${id}) : installez celui-ci, ou un autre de la collection d’OVS s’il tourne mieux sur ce PC. Dites-moi d’abord sa taille et sa licence.`,
  requestFind: (kind, job, tool, project, pc) =>
    `Pour « ${tool} » dans le projet « ${project} », il me faut ${inside(kind)} La tâche s’appelle « ${job} ». Cherchez d’abord dans la collection de modèles d’OVS (find_models). Si aucun ne tourne sur ce PC (${pc}), trouvez-en un ailleurs, dites-moi lequel, avec sa taille et sa licence, puis faites-le fonctionner avec write_model. Ce qu’il reçoit et ce qu’il doit renvoyer est décrit dans get_guide("models"), "A model for one of OVS's tools".`,
  older: (list) => `Déjà installé, mais d’avant cet outil : ${list}. Votre agent doit refaire la connexion du modèle pour qu’OVS s’en serve ici.`,
  requestOlder: (ids, job) =>
    `Déjà installé : ${ids}. Connecté avant que la tâche « ${job} » ait ses règles, donc OVS ne peut pas s’en servir ici. Si l’un d’eux convient à ce PC, ne cherchez pas d’autre modèle : réécrivez sa connexion pour « ${job} » avec write_model, sous le même id.`,
  noGpu: 'aucune carte graphique utilisable par OVS',
}
