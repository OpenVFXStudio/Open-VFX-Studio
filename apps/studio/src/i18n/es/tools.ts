// The Spanish of the tools en.ts takes from files of their own: the Needs model card (needs.ts), Steady and Follow (track.ts), the word being
// said (spoken.ts), one colour (filters.ts), noise (noise.ts), the public model collection (collection.ts).
import type { Messages } from '../en'
import { El, q } from './say'
import type { pausesEn } from '../pauses'
import type { saidEn } from '../said'
import type { voiceEn } from '../voice'

export const needsEs: Messages['needs'] = {
  mark: 'Falta modelo',
  markOf: (tool) => `${tool}: falta un modelo`,
  title: (tool) => `“${tool}” necesita un modelo`,
  kind: {
    segment: 'Un modelo que traza el contorno de lo que señalas y lo sigue.',
    'cut-out': 'Un modelo que recorta a las personas de un video.',
    detect: 'Un modelo que busca objetos a partir de palabras.',
    'remove-object': 'Un modelo que borra un objeto de la imagen.',
    'upscale-video': 'Un modelo que amplía un video y le da más detalle.',
    'frames-between': 'Un modelo que dibuja los fotogramas entre dos fotogramas.',
    'speech-to-text': 'Un modelo que pasa la voz a texto.',
    depth: 'Un modelo que crea un mapa de profundidad.',
    pose: 'Un modelo que encuentra las articulaciones del cuerpo.',
    'pose-whole-body': 'Un modelo que encuentra puntos del cuerpo, las manos y la cara.',
    'track-points': 'Un modelo que sigue puntos a lo largo de un video.',
    'clean-sound': 'Un modelo que quita el ruido de la voz.',
  },
  kindOther: 'Un modelo que hace esta tarea.',
  ask: 'Pedir al agente',
  connect: 'Conectar agente',
  library: 'Biblioteca de modelos',
  close: 'Cerrar',
  reading: 'Buscando en la biblioteca de modelos…',
  request: (name, id, job, tool, project) =>
    `Para usar “${tool}” en el proyecto “${project}” necesito un modelo para la tarea “${job}”. En la biblioteca de modelos está ${name} (${id}): instala ese, u otro de la colección de OVS si funciona mejor en este equipo. Antes de instalarlo, dime cuánto ocupa y qué licencia tiene.`,
  // The kind is a sentence of its own on the card; here it goes on after a colon.
  requestFind: (kind, job, tool, project, pc) =>
    `Para usar “${tool}” en el proyecto “${project}” necesito esto: ${kind.charAt(0).toLowerCase()}${kind.slice(1)} La tarea es “${job}”. Busca primero en la colección de modelos de OVS (find_models). Si no tiene ninguno que funcione en este equipo (${pc}), busca otro, dime cuál es, cuánto ocupa y qué licencia tiene, y luego haz que funcione con write_model. Lo que recibe y lo que debe devolver está en get_guide("models"), "A model for one of OVS's tools".`,
  older: (list) => `Ya instalado, pero de antes de esta función: ${list}. Tu agente tiene que volver a conectar el modelo para que OVS pueda usarlo aquí.`,
  requestOlder: (ids, job) =>
    `Ya instalado: ${ids}. Se conectó antes de que la tarea “${job}” tuviera reglas, así que OVS no puede usarlo aquí. Si alguno va bien en este equipo, no busques otro modelo: reescribe su conexión para “${job}” con write_model, con el mismo id.`,
  noGpu: 'sin tarjeta gráfica que OVS pueda usar',
}

export const trackEs: Messages['track'] = {
  steady: {
    title: 'Estabilización',
    hint: 'Quita el temblor de las tomas cámara en mano.',
    go: 'Estabilizar',
    amount: 'Intensidad',
    remove: 'Quitar',
    measuring: (percent) => `Midiendo el temblor: ${percent}`,
    cancel: 'Cancelar',
    zoom: (percent) => `Imagen ampliada un ${percent} para que no se vean los bordes.`,
    preparing: 'Estabilizando…',
    shownUnsteady: 'Sin estabilizar',
    shownUnsteadyWhy: 'No se pudo crear la vista previa. La exportación sí sale estabilizada.',
  },
  follow: {
    title: 'Seguimiento',
    hint: 'Fija esto a algo que se mueve en el video de debajo.',
    object: 'Seguir objeto',
    area: 'Seguir zona',
    also: 'También',
    size: 'Tamaño',
    turn: 'Giro',
    why: {
      object: 'Tus modelos lo encuentran y lo siguen, aunque se tape y reaparezca',
      area: 'Sigue los detalles de una zona de la imagen, sin modelo',
      size: 'Crece y se reduce con el objeto',
      turn: 'Gira con el objeto',
    },
    point: 'Arrastra un recuadro a su alrededor o haz clic encima.',
    following: (percent) => `Siguiendo: ${percent}`,
    done: 'Ya lo sigue.',
    keptUpTo: (time) => `Se perdió en ${time}. Se conserva lo anterior.`,
    keptFrom: (time) => `No se encontró antes de ${time}. Se conserva lo posterior.`,
    keptBetween: (from, to) => `Solo se encontró de ${from} a ${to}. Se conserva ese tramo.`,
    objectFinds: '“Seguir objeto” vuelve a encontrar lo que se pierde.',
    notDone: 'No se pudo seguir. Elige otra zona u otro momento.',
    failed: {
      NothingToHold: 'Esa zona tiene muy poco detalle. Elige una con algún borde o usa “Seguir objeto”.',
      ObjectNotFollowed: 'El modelo no lo encontró. Elige un momento en que se vea bien.',
      LostAtOnce: 'Se perdió en el fotograma siguiente. Elige una parte más grande.',
      NotThere: 'El clip cambió mientras tanto. Vuelve a empezar el seguimiento.',
    },
  },
}

export const spokenEs: Messages['spoken'] = {
  title: 'Palabra actual',
  shows: 'Resaltado',
  ways: { none: 'Ninguno', color: 'Color', box: 'Caja', size: 'Tamaño' },
  color: 'Color',
  reveal: 'Una a una',
  presets: { lit: 'Iluminado', wordBox: 'Caja móvil', pop: 'Pop' },
  missing: (lines) => `${q(lines, 'línea', 'líneas')} sin tiempos por palabra.`,
  even: 'Repartir por igual',
  evenHint: 'Según la longitud de cada palabra',
  sound: 'Según el sonido',
  soundHint: (model) => `${model} escucha y detecta cuándo se dice cada palabra`,
  edit: 'Tiempos por palabra',
}

export const filtersEs: Messages['filters'] = {
  oneColour: {
    title: 'Un solo color',
    hint: 'Los cambios de color solo afectan a las partes parecidas al color que elijas.',
    pickWhy: 'Haz clic en la imagen, en el color que quieres cambiar',
    pickHint: 'Haz clic en el color que quieres cambiar. Esc para salir.',
    colour: 'Color elegido',
    invertWhy: 'Cambia todo menos este color',
    show: 'Mostrar',
    showWhy: 'Mostrar las partes elegidas, solo en la vista previa',
    next: 'Ahora cambia el color.',
  },
  motionBlur: 'Motion blur',
}

export const noiseEs: Messages['noise'] = {
  title: 'Ruido',
  remove: 'Quitar ruido',
  removeHint: 'Conserva las voces y quita lo demás: tráfico, viento, teclado, gente.',
  notCleaned: 'Una parte de este clip aún no está limpia: suena como se grabó.',
  exportNotCleaned: 'Un clip tiene una parte que aún no está limpia. Pulsa “Quitar ruido” en su pestaña Sonido o restablece sus ajustes de ruido.',
  keep: 'Voces que se conservan',
  everyVoice: 'Todas las voces',
  mainVoice: 'Voz principal',
  redo: 'Limpiar de nuevo',
  redoHint: (model) => `Se limpió con otro modelo. Limpia el sonido de nuevo con ${model}`,
  onTrackHint: 'Quita el ruido de todos los clips de esta pista del mismo modo',
  humHint: 'Para el ruido constante: zumbido y siseo.',
  unsteady: 'El ruido de este clip va y viene. Para eso está “Quitar ruido”.',
  before: 'Antes',
  beforeHint: 'Reproduce el clip sin los ajustes de ruido hasta que lo pulses de nuevo',
}

export const collectionEs: Messages['collection'] = {
  cap: { 'clean-sound': 'Quitar ruido', 'track-points': 'Seguir puntos', 'remove-object': 'Quitar objetos', 'frames-between': 'Cámara lenta fluida' },
  // Inside modelStore.askAgentFor: "Busca un modelo que …".
  ask: { 'clean-sound': 'quite el ruido de la voz', 'track-points': 'siga puntos en un video', 'remove-object': 'quite objetos de un video', 'frames-between': 'dibuje los fotogramas entre dos fotogramas' },
  tried: (work, card, date) => `Probado: ${work} (${card}, ${date})`,
  triedTook: (work, seconds, card, date) => `Probado: ${work}, ${seconds} s (${card}, ${date})`,
  needs: (size) => `Necesita ${size} de memoria de la GPU`,
  forThisPc: 'Para este equipo',
  withdrawn: (why) => `Retirado por OVS: ${why}`,
  newer: 'Hay una versión más nueva.',
  updates: 'Actualizaciones de modelos',
  hasNew: (name) => `Hay una versión nueva de ${name}.`,
  haveNew: (n) => `${n} modelos tienen una versión nueva.`,
  updateAll: 'Actualizar todo',
  update: 'Actualizar',
  page: 'Página del modelo',
  install: 'Instalar',
  testAsk: (name) => `${name} está instalado. ¿Probarlo en este equipo?`,
  test: 'Probar',
  notNow: 'Ahora no',
  testing: 'Prueba del modelo',
  works: (name) => `${name} funciona en este equipo.`,
  testFailed: (name) => `${name} no funcionó en este equipo.`,
  fix: 'Arreglar con el agente',
  fixText: (name, why) => `El modelo ${name} no funciona en este equipo. Haz que funcione aquí. Lo que dijo la prueba: ${why}`,
  close: 'Cerrar',
  list: (date) => `Lista del ${date}`,
  leftOut: (n) => `${q(n, 'modelo más necesita', 'modelos más necesitan')} una versión más nueva de Open VFX Studio.`,
  needsNewer: 'Los modelos nuevos necesitan una versión más nueva de Open VFX Studio. Los que hay aquí siguen funcionando.',
  refused: {
    Withdrawn: 'OVS retiró este modelo. Ya no se puede instalar.',
    NoUpdate: 'Ya está actualizado.',
    RegistryUnavailable: 'No se pudo actualizar la lista. Se mantiene la que hay.',
  },
}

/** voice.ts: a voice recorded while the timeline plays. */
export const voiceEs: typeof voiceEn = {
  record: 'Grabar voz',
  which: 'Elegir micrófono',
  silent: 'El video se reproduce sin sonido mientras hablas.',
  micGone: 'El micrófono se desconectó. Lo que dijiste está guardado.',
}

/** said.ts: the search in what is said. */
export const saidEs: typeof saidEn = {
  title: 'Lo que se dice',
  play: 'Reproducir esta parte',
  stop: 'Detener',
  noFile: 'Ningún archivo con ese nombre',
  unheard: (n) => (n === 1 ? '1 archivo sin escuchar' : `${n} archivos sin escuchar`),
  listen: 'Buscar voz',
  listening: (n) => (n === 1 ? 'Escuchando 1 archivo…' : `Escuchando ${n} archivos…`),
}

/** pauses.ts: the list of pauses and ums. */
export const pausesEs: typeof pausesEn = {
  title: 'Pausas y muletillas',
  where: 'Dónde',
  all: 'Todo',
  clips: 'Clips seleccionados',
  what: 'Qué',
  pauses: 'Pausas',
  ums: 'Muletillas',
  atLeast: 'Mínimo',
  breath: 'Respiro',
  unit: 's',
  every: 'Marcar todo',
  ticked: (n, time) => `${n} ${n === 1 ? 'marcada' : 'marcadas'} · ${time}`,
  nothing: 'Nada marcado',
  pause: 'Pausa',
  pauseAt: (at, time) => `Pausa en ${at}, ${time}`,
  um: (word, at) => `“${word}” en ${at}`,
  play: (name) => `Reproducir: ${name}`,
  stop: (name) => `Detener: ${name}`,
  noSound: 'Aquí no hay sonido.',
  silent: 'Aquí no habla nadie.',
  none: 'Ninguna pausa tan larga.',
  noUms: 'No hay ninguna.',
  sounds: 'Sonidos',
  sound: 'Sonido',
  soundAt: (at, time) => `Sonido en ${at}, ${time}`,
  noSounds: 'No hay ninguno.',
  missed: 'Puede faltar alguna muletilla. Mira también en Sonidos.',
  soundsHint: 'Un sonido sin palabra: una muletilla, una respiración, una risa.',
  unheard: (n) => (n === 1 ? '1 archivo por analizar' : `${n} archivos por analizar`),
  listen: 'Buscar muletillas',
  allBreath: 'No hay nada que cortar: el respiro lo necesita todo.',
  more: (n) => `y ${n} más`,
  language: 'Idioma',
  words: 'Palabras buscadas',
  wordsHint: 'Separadas por comas',
  reset: 'Restablecer',
  resetHint: 'Vuelve a las palabras iniciales',
}
