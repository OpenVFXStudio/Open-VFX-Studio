// The German of the parts that have files of their own in English: words.ts, spoken.ts, cuts.ts, project.ts, alerts.ts, own.ts,
// filters.ts, noise.ts, track.ts, needs.ts, collection.ts.
import type { alertsEn } from '../alerts'
import type { collectionEn } from '../collection'
import type { cutsEn } from '../cuts'
import type { filtersEn } from '../filters'
import type { needsEn } from '../needs'
import type { noiseEn } from '../noise'
import type { ownEn } from '../own'
import type { projectEn } from '../project'
import type { spokenEn } from '../spoken'
import type { trackEn } from '../track'
import type { wordsEn } from '../words'
import { Der, f, n } from './say'
import type { saidEn } from '../said'
import type { voiceEn } from '../voice'

export const wordsDe: typeof wordsEn = {
  captions: 'Untertitel',
  list: 'Untertitelzeilen',
  allTracks: 'Alle Untertitelspuren',
  track: (name) => `Untertitelspur: ${name}`,
  newTrack: 'Neue Untertitelspur',
  count: (lines) => n(lines, 'Zeile', 'Zeilen'),
  found: (lines, all) => `${f.num(lines)} von ${f.num(all)}`,
  add: 'Neue Zeile',
  addHint: 'Neue Zeile am Abspielkopf',
  more: 'Mehr',
  empty: 'Noch keine Untertitel. Fügen Sie eine Zeile hinzu oder lassen Sie den Agenten mitschreiben, was gesagt wird.',
  emptyTrack: 'Auf dieser Spur gibt es noch keine Zeilen.',
  nothingFound: 'Diese Wörter kommen in keiner Zeile vor.',
  search: 'Untertitel durchsuchen',
  matchCase: 'Groß-/Kleinschreibung',
  replace: 'Ersetzen',
  replaceWith: 'Ersetzen durch',
  replaceAll: 'Alle ersetzen',
  replaced: (lines) => `${n(lines, 'Zeile', 'Zeilen')} geändert.`,
  closeSearch: 'Suche leeren',
  text: 'Untertiteltext',
  start: 'Anfang',
  end: 'Ende',
  split: 'Am Textcursor teilen',
  join: 'Mit der nächsten Zeile verbinden',
  remove: 'Löschen…',
  removeOnly: (lines) => (lines === 1 ? 'Nur den Untertitel löschen' : `Nur die ${f.num(lines)} Untertitel löschen`),
  cutOut: 'Aus dem Video herausschneiden…',
  cut: {
    title: 'Aus dem Video herausschneiden',
    what: (time: string) => `${time} fallen weg, der Rest rückt nach.`,
    tracks: 'Wird herausgeschnitten aus',
    goes: (whole, part, captions) =>
      f.list([whole && `${captions ? n(whole, 'Zeile', 'Zeilen') : n(whole, 'Clip', 'Clips')} weg`, part && `${f.num(part)} kürzer`].filter((x): x is string => !!x)),
    seconds: (s) => `${f.num(s, 2)} s`,
    stays: 'Bleibt, wie es ist',
    locked: 'Gesperrt, bleibt, wie es ist',
    more: (lines) => `und ${n(lines, 'weitere Zeile', 'weitere Zeilen')}`,
    go: 'Herausschneiden',
    done: (time) => `${time} aus dem Video herausgeschnitten.`,
  },
  look: {
    title: 'Aussehen',
    appliesTo: 'Gilt für',
    track: 'Ganze Spur',
    lines: (x) => (x === 1 ? 'Diese Zeile' : n(x, 'Zeile', 'Zeilen')),
    locked: 'Diese Spur ist gesperrt.',
    asTrack: 'Wie die Spur',
    presets: { clean: 'Schlicht', soft: 'Weich', box: 'Kasten', card: 'Karte', big: 'Groß', yellow: 'Gelb' },
    words: 'Text',
    font: 'Schriftart',
    size: 'Größe',
    weight: 'Schriftstärke',
    color: 'Farbe',
    outline: 'Kontur',
    outlineColor: 'Konturfarbe',
    shadow: 'Schatten',
    box: 'Hintergrund',
    background: 'Anzeigen',
    boxColor: 'Hintergrundfarbe',
    backgroundOpacity: 'Deckkraft',
    position: 'Position',
    place: 'Platz',
    places: { top: 'Oben', middle: 'Mitte', bottom: 'Unten' },
    align: 'Ausrichtung',
    aligns: { left: 'Links', center: 'Mitte', right: 'Rechts' },
    dx: 'Nach rechts',
    dy: 'Nach unten',
    width: 'Zeilenbreite',
  },
  texts: {
    title: 'Titel',
    fields: 'Texteinstellungen',
    add: (name) => `Hinzufügen: ${name}`,
    addHint: 'Am Abspielkopf hinzufügen',
    hint: 'In die Timeline ziehen oder doppelklicken.',
    failed: 'Die Titel konnten nicht gelesen werden. Starten Sie OVS neu.',
    notAdded: (why) => `Der Titel wurde nicht hinzugefügt. ${why}`,
    seconds: 's',
    newLine: 'Umschalt+Eingabe: neue Zeile',
    places: { 'top-left': 'Oben links', 'top-center': 'Oben', 'top-right': 'Oben rechts', 'middle-left': 'Links', 'middle-center': 'Mitte', 'middle-right': 'Rechts', 'bottom-left': 'Unten links', 'bottom-center': 'Unten', 'bottom-right': 'Unten rechts' },
  },
  shift: 'Zeilen zeitlich verschieben…',
  shiftTitle: 'Zeilen zeitlich verschieben',
  shiftBy: 'Um (Sekunden)',
  shiftHint: 'Später: 0.5, früher: -0.5',
  shiftWhich: 'Zeilen',
  shiftScope: { chosen: 'Ausgewählte Zeilen', later: 'Diese Zeile und alle danach', all: 'Alle angezeigten Zeilen' },
  shiftGo: 'Verschieben',
  close: 'Schließen',
  noRoom: 'Hier ist kein Platz für eine Zeile.',
  timesHeld: 'Die Zeile reicht nur bis zu ihren Nachbarn, damit sich nichts überschneidet.',
  badTime: 'Schreiben Sie eine Zeit wie 12.5 oder 1:02.5.',
  splitWhere: 'Setzen Sie den Textcursor zuerst zwischen zwei Wörter.',
  lineLabel: (start, text) => `${start} ${text}`,
  edits: { splitLine: 'Untertitel teilen', joinLine: 'Untertitel verbinden', replaceText: 'In Untertiteln ersetzen', shiftLines: 'Untertitel verschieben', cutWords: 'Aus dem Video herausschneiden', captionLook: 'Aussehen der Untertitel', textFields: 'Texteinstellungen', addText: 'Titel hinzufügen' },
}

export const spokenDe: typeof spokenEn = {
  title: 'Gesprochenes Wort',
  shows: 'Hervorheben',
  ways: { none: 'Aus', color: 'Farbe', box: 'Kasten', size: 'Größe' },
  color: 'Farbe',
  reveal: 'Wort für Wort',
  presets: { lit: 'Farbig', wordBox: 'Wortkasten', pop: 'Pop' },
  missing: (lines) => `${n(lines, 'Zeile hat', 'Zeilen haben')} keine Wortzeiten.`,
  even: 'Gleichmäßig verteilen',
  evenHint: 'Jedes Wort bekommt Zeit nach seiner Länge',
  sound: 'Aus dem Ton',
  soundHint: (model) => `${model} hört zu und findet, wann jedes Wort gesagt wird`,
  edit: 'Wortzeiten',
}

export const cutsDe: typeof cutsEn = {
  describeHint: 'Sagen Sie dem Agenten, was der Übergang tun soll',
  title: 'Übergänge',
  rail: 'Übergänge',
  one: 'Übergang',
  soundOne: 'Tonüberblendung',
  fades: 'Ein- und Ausblenden',
  kinds: { dissolve: 'Überblendung', dip: 'Farbblende', push: 'Schieben', wipe: 'Wischen', zoom: 'Zoom', whip: 'Reißschwenk' },
  about: {
    dissolve: 'Ein Bild geht weich ins nächste über',
    dip: 'Über eine Farbe zum nächsten Bild',
    push: 'Das nächste Bild schiebt dieses weg',
    wipe: 'Eine Kante deckt das nächste Bild auf',
    zoom: 'Schnell hinein und aus dem nächsten Bild heraus',
    whip: 'Ein schneller, unscharfer Schwenk zum nächsten Bild',
  },
  settings: { color: 'Farbe', direction: 'Richtung', softness: 'Weichheit', amount: 'Stärke', blur: 'Unschärfe' },
  directions: { left: 'Links', right: 'Rechts', up: 'Oben', down: 'Unten', 'up-left': 'Oben links', 'up-right': 'Oben rechts', 'down-left': 'Unten links', 'down-right': 'Unten rechts' },
  kind: 'Art',
  length: 'Länge',
  seconds: 's',
  place: 'Lage',
  align: { end: 'Davor', center: 'Mitte', start: 'Danach' },
  sound: 'Ton auch überblenden',
  fadeIn: 'Einblenden',
  fadeOut: 'Ausblenden',
  fadeTag: (dir, time) => `${dir === 'in' ? 'Einblenden' : 'Ausblenden'} ${time}`,
  remove: 'Übergang entfernen',
  several: (count) => `${n(count, 'Übergang', 'Übergänge')} ausgewählt: Änderungen gelten für alle`,
  between: (from, to) => `${from} → ${to}`,
  shortened: (time) => `Zwischen den Clips ist nur Platz für ${time}.`,
  heldBoth: (a, b) => `Am Schnitt fehlt Material: Die Clips stehen ${a} s und ${b} s lang still.`,
  heldFrom: (a) => `Nach dem ersten Clip fehlt Material: Er steht ${a} s lang still.`,
  heldTo: (b) => `Vor dem zweiten Clip fehlt Material: Er steht ${b} s lang still.`,
  holds: (still, of) =>
    of === 1 ? 'Einem Clip fehlt am Schnitt Material, daher steht sein Randbild still. Trimmen Sie ihn, damit er weiterläuft.' : `Bei ${f.num(still)} von ${f.num(of)} Schnitten fehlt einem Clip Material, daher steht sein Randbild still.`,
  noCut: 'Hier ist kein Schnitt. Für einen Übergang müssen sich zwei Clips berühren.',
  locked: 'Diese Spur ist gesperrt. Entsperren Sie sie, um ihre Übergänge zu ändern.',
  menu: 'Aktionen für diesen Schnitt',
  asDefault: 'Als Standard verwenden',
  isDefault: 'Standard',
  openSettings: 'Einstellungen',
  hint: 'In der Timeline auf einen Schnitt ziehen',
  addTo: (count) => (count === 1 ? 'Zum Schnitt hinzufügen' : `Zu ${f.num(count)} ausgewählten Schnitten hinzufügen`),
  add: (name) => `Hinzufügen: ${name}`,
  pages: 'Für Sie erstellt',
  describe: 'Neuer Übergang',
  describeDraft: 'Erstell eine neue Übergangsseite und setz sie auf den Schnitt am Abspielkopf: ',
  edit: { transition: 'Übergang', transitionOff: 'Übergang entfernen', fade: 'Ein-/Ausblenden' },
}

export const projectDe: typeof projectEn = {
  openFolder: 'Ordner öffnen',
  size: 'Bildgröße',
  shapes: { '16:9': 'Querformat', '9:16': 'Hochformat (Shorts, Reels)', '1:1': 'Quadratisch', '4:5': 'Hochformat (Instagram)', '21:9': 'Breit wie im Kino' },
  width: 'Breite in Pixeln',
  height: 'Höhe in Pixeln',
  apply: 'Anwenden',
  range: 'Ganze Zahlen von 16 bis 8192.',
  frameRate: 'Framerate',
  rateFixed: 'Nur änderbar, solange die Timeline leer ist.',
}

export const alertsDe: typeof alertsEn = {
  closing: {
    ask: { close: 'OVS arbeitet noch. Trotzdem schließen?', update: 'OVS arbeitet noch. Trotzdem aktualisieren?' },
    done: 'Die Arbeit ist fertig.',
    keep: 'Weiterarbeiten',
    whenDone: { close: 'Danach schließen', update: 'Danach aktualisieren' },
    now: { close: 'Jetzt schließen', update: 'Jetzt aktualisieren' },
    go: { close: 'OVS schließen', update: 'Jetzt aktualisieren' },
    waiting: 'wartet',
    working: 'arbeitet',
    lost: { close: 'Der Fortschritt geht verloren', update: 'Der Fortschritt geht verloren' },
    more: (x) => `und ${n(x, 'weiterer Auftrag', 'weitere Aufträge')}`,
    region: 'Schließt danach',
    strip: { close: 'OVS schließt sich, sobald die Arbeit fertig ist', update: 'OVS wird aktualisiert, sobald die Arbeit fertig ist' },
    keepOpen: 'Offen lassen',
    stayed: (names) => `OVS ist offen geblieben. Nicht fertig geworden: ${names}`,
    stayedCore: 'OVS ist offen geblieben: Sein Kern wurde beendet, daher wurde die Arbeit nicht fertig.',
    dismiss: 'Schließen',
  },
  notify: {
    section: 'Benachrichtigungen',
    on: 'Benachrichtigungen anzeigen',
    onHint: 'Wenn etwas fertig wird, das mindestens 10 Sekunden gedauert hat, und Sie in einem anderen Fenster sind.',
    which: 'Benachrichtigen über',
    kinds: { renders: 'Exporte', made: 'Mit KI Erstelltes', installs: 'Installationen', agent: 'Agent: fertig oder wartet auf eine Antwort' },
    sound: 'Ton',
    mute: 'Stummschalten',
    muteFor: { off: 'Aus', hour: '1 Stunde', morning: 'Bis morgen früh', always: 'Bis ich sie einschalte' },
    mutedUntil: (when) => `Stumm bis ${when}`,
    muted: 'Stumm',
    turnOn: 'Einschalten',
    bell: 'Benachrichtigungen stummschalten',
    test: 'Test senden',
    windowsOff: 'Benachrichtigungen für OVS sind in Windows ausgeschaltet.',
    openWindows: 'Einstellungen',
    dev: 'Aus dem Quellcode gestartet, sendet OVS keine Benachrichtigungen.',
    desktopOnly: 'Benachrichtigungen gibt es nur in der Desktop-App.',
  },
}

export const ownDe: typeof ownEn = {
  effects: {
    'chromatic-aberration': {
      title: 'Farbfehler',
      about: 'Zieht Rot und Blau entlang eines Winkels auseinander (0 Grad ist rechts, 90 unten), wie ein billiges Objektiv, das nicht alle Farben scharf stellt.',
      labels: { amount: 'Stärke (Pixel)', angle: 'Winkel (Grad, 0 = rechts, 90 = unten)' },
    },
    'film-grain': {
      title: 'Filmkorn',
      about: 'Legt feines Rauschen übers Bild, das sich mit jedem Frame ändert, wie das Korn alter Filme.',
      labels: { amount: 'Stärke', size: 'Korngröße', mono: 'Schwarz-weißes Korn' },
    },
    glitch: {
      title: 'Glitch',
      about: 'Zerlegt das Bild in Streifen, schiebt einige zur Seite und versetzt ihre Farben, wie bei einem gestörten Signal.',
      labels: { strength: 'Stärke', blocks: 'Streifen', speed: 'Wechsel pro Sekunde' },
    },
    vignette: {
      title: 'Vignette',
      about: 'Dunkelt die Bildecken ab oder färbt sie ein, damit der Blick in der Mitte bleibt.',
      labels: { amount: 'Stärke', softness: 'Weichheit', color: 'Farbe' },
    },
  },
  fields: { color: 'Farbe', accent: 'Akzentfarbe', font: 'Schriftart', size: 'Größe', inSec: 'Dauer Einblenden', outSec: 'Dauer Ausblenden', place: 'Position', boxColor: 'Kastenfarbe' },
  texts: {
    'text-chapter': {
      title: 'Kapitel',
      fields: { label: 'Nummer', title: 'Titel', background: 'Hintergrund' },
      props: { label: 'Teil 1', title: 'Wie alles begann' },
    },
    'text-headline': {
      title: 'Schlagzeile',
      fields: { title: 'Schlagzeile', sub: 'Zeile darunter' },
      props: { title: 'Die große Idee', sub: 'Was sie für Sie bedeutet' },
    },
    'text-hook': {
      title: 'Aufhänger',
      fields: { text: 'Zeilen', accent: 'Kasten der letzten Zeile' },
      props: { text: 'Das verrät\nIhnen niemand\nüber Videoschnitt' },
    },
    'text-lower-third': {
      title: 'Name und Funktion',
      fields: { name: 'Name', role: 'Funktion', plate: 'Tafel', plateColor: 'Tafelfarbe' },
      props: { name: 'Kim Berger', role: 'Bildgestaltung' },
    },
    'text-plain': {
      title: 'Text',
      fields: { text: 'Text', box: 'Kasten' },
      props: { text: 'Text eingeben' },
    },
    'text-quote': {
      title: 'Zitat',
      fields: { quote: 'Zitat', author: 'Von wem', shade: 'Bild abdunkeln' },
      props: { quote: 'Einfachheit ist die höchste Form der Raffinesse.', author: 'Leonardo da Vinci' },
    },
    'text-tag': {
      title: 'Ort und Zeit',
      fields: { where: 'Ort', when: 'Zeit', pin: 'Nadel' },
      props: { where: 'Hamburg, Hafen', when: '7:40 Uhr' },
    },
  },
}

export const filtersDe: typeof filtersEn = {
  oneColour: {
    title: 'Nur eine Farbe',
    hint: 'Farbänderungen wirken nur dort, wo das Bild der gewählten Farbe ähnelt.',
    pickWhy: 'Klicken Sie im Bild auf die Farbe, die sich ändern soll',
    pickHint: 'Auf die Farbe klicken, die sich ändern soll. Esc bricht ab.',
    colour: 'Gewählte Farbe',
    invertWhy: 'Alles außer dieser Farbe ändern',
    show: 'Anzeigen',
    showWhy: 'Zeigt, was ausgewählt ist, nur in der Vorschau',
    next: 'Ändern Sie jetzt die Farbe.',
  },
  // "Bewegungsunschärfe" is cut off beside its slider.
  motionBlur: 'Motion Blur',
}

export const noiseDe: typeof noiseEn = {
  title: 'Störgeräusche',
  remove: 'Störgeräusche entfernen',
  removeHint: 'Behält die Stimmen und entfernt den Rest: Verkehr, Wind, Tippen, eine Menschenmenge.',
  notCleaned: 'Ein Teil dieses Clips ist noch nicht bereinigt. Dort hören Sie den unbearbeiteten Ton.',
  exportNotCleaned: 'Ein Clip ist noch nicht ganz bereinigt. Klicken Sie für ihn unter „Ton“ auf „Störgeräusche entfernen“ oder setzen Sie dort den Abschnitt „Störgeräusche“ zurück.',
  keep: 'Stimmen, die bleiben',
  everyVoice: 'Alle Stimmen',
  mainVoice: 'Hauptstimme',
  redo: 'Neu berechnen',
  redoHint: (model) => `Mit einem anderen Modell bereinigt. Mit ${model} neu berechnen`,
  onTrackHint: 'Entfernt die Störgeräusche aller Clips dieser Spur auf dieselbe Weise',
  humHint: 'Für gleichbleibende Geräusche: Brummen und Rauschen.',
  unsteady: 'Die Störgeräusche in diesem Clip kommen und gehen. Dafür ist „Störgeräusche entfernen“ da.',
  before: 'Vorher',
  beforeHint: 'Spielt den Clip mit allen Störgeräuschen ab, bis Sie noch einmal klicken',
}

export const trackDe: typeof trackEn = {
  steady: {
    title: 'Stabilisieren',
    hint: 'Beruhigt verwackelte Aufnahmen aus der Hand.',
    go: 'Stabilisieren',
    amount: 'Stärke',
    remove: 'Entfernen',
    measuring: (percent) => `Wackeln wird gemessen, ${percent}`,
    cancel: 'Abbrechen',
    zoom: (percent) => `Um ${percent} vergrößert, damit kein Rand zu sehen ist.`,
    preparing: 'Wird stabilisiert…',
    shownUnsteady: 'Nicht stabilisiert',
    shownUnsteadyWhy: 'Die Vorschau konnte nicht erstellt werden. Der Export wird trotzdem stabilisiert.',
  },
  follow: {
    title: 'Verfolgen',
    hint: 'Heftet dies an etwas, das sich im Video darunter bewegt.',
    object: 'Objekt verfolgen',
    area: 'Bereich verfolgen',
    also: 'Auch',
    size: 'Größe',
    turn: 'Drehung',
    why: {
      object: 'Ihre Modelle finden es und bleiben daran, auch wenn es zwischendurch verdeckt war',
      area: 'Folgt dem Muster einer Stelle, ohne Modell',
      size: 'Wächst und schrumpft mit',
      turn: 'Dreht sich mit',
    },
    point: 'Einen Rahmen darum ziehen oder darauf klicken.',
    following: (percent) => `Wird verfolgt, ${percent}`,
    done: 'Es folgt jetzt der Bewegung.',
    keptUpTo: (time) => `Bei ${time} ging das Ziel verloren. Der Teil davor bleibt erhalten.`,
    keptFrom: (time) => `Vor ${time} wurde das Ziel nicht gefunden. Der Teil danach bleibt erhalten.`,
    keptBetween: (from, to) => `Das Ziel wurde nur von ${from} bis ${to} gefunden. Dieser Teil bleibt erhalten.`,
    objectFinds: '„Objekt verfolgen“ findet Verlorenes wieder.',
    notDone: 'Das Ziel konnte nicht verfolgt werden. Wählen Sie eine andere Stelle oder einen anderen Moment.',
    failed: {
      NothingToHold: 'Diese Stelle ist zu gleichförmig. Wählen Sie eine mit einer deutlichen Kante oder nehmen Sie „Objekt verfolgen“.',
      ObjectNotFollowed: 'Das Modell hat das Objekt nicht gefunden. Wählen Sie einen Moment, in dem es gut zu sehen ist.',
      LostAtOnce: 'Das Ziel ging schon im nächsten Frame verloren. Wählen Sie einen größeren Teil davon.',
      NotThere: 'Der Clip wurde inzwischen geändert. Starten Sie das Verfolgen noch einmal.',
    },
  },
}

export const needsDe: typeof needsEn = {
  mark: 'Modell nötig',
  markOf: (tool) => `${tool}: Modell nötig`,
  title: (tool) => `„${tool}“ braucht ein Modell`,
  // Also said to the agent in the person's name: no "Sie".
  kind: {
    segment: 'Ein Modell, das den Umriss eines angeklickten Objekts findet und verfolgt.',
    matte: 'Ein Modell, das Personen in einem Video freistellt.',
    detect: 'Ein Modell, das Dinge anhand von Wörtern findet.',
    inpaint: 'Ein Modell, das ein Objekt wegretuschiert.',
    'speech-to-text': 'Ein Modell, das Sprache in Text umwandelt.',
    depth: 'Ein Modell, das ein Tiefenbild erstellt.',
    pose: 'Ein Modell, das die Gelenke des Körpers findet.',
    'pose-whole-body': 'Ein Modell, das Punkte an Körper, Händen und Gesicht findet.',
    'track-points': 'Ein Modell, das Punkte durch ein Video verfolgt.',
    'clean-sound': 'Ein Modell, das Störgeräusche aus Sprache entfernt.',
  },
  kindOther: 'Ein Modell, das diese Aufgabe erledigt.',
  ask: 'Agent fragen',
  connect: 'Agent verbinden',
  library: 'Modellbibliothek',
  close: 'Schließen',
  reading: 'Modellbibliothek wird durchsucht…',
  request: (name, id, job, tool, project) =>
    `Für „${tool}“ im Projekt „${project}“ brauche ich ein Modell für die Aufgabe „${job}“. In der Modellbibliothek gibt es ${name} (${id}): Installier dieses oder ein anderes aus der eigenen Sammlung von OVS, wenn das auf diesem PC besser läuft. Nenn mir vorher Größe und Lizenz.`,
  requestFind: (kind, job, tool, project, pc) =>
    `Für „${tool}“ im Projekt „${project}“ brauche ich Folgendes: ${kind} Die Aufgabe heißt „${job}“. Such zuerst in der eigenen Modellsammlung von OVS (find_models). Wenn dort keines auf diesem PC läuft (${pc}), such ein anderes, sag mir, was es ist, wie groß es ist und welche Lizenz es hat, und bring es dann mit write_model zum Laufen. Was es bekommt und zurückgeben muss, steht in get_guide("models") unter "A model for one of OVS's tools".`,
  noGpu: 'keine Grafikkarte, die OVS nutzen kann',
}

export const collectionDe: typeof collectionEn = {
  collection: {
    cap: { 'clean-sound': 'Störgeräusche', 'track-points': 'Punkte verfolgen' },
    ask: { 'clean-sound': 'Störgeräusche aus Sprache entfernt', 'track-points': 'Punkte im Video verfolgt' },
    untried: 'Auf dieser Art PC noch nicht ausprobiert.',
    tried: (work, card, date) => `Ausprobiert: ${work} (${card}, ${date})`,
    triedTook: (work, seconds, card, date) => `Ausprobiert: ${work}, ${seconds} s (${card}, ${date})`,
    elsewhere: 'Nur auf einer anderen Art PC ausprobiert.',
    withdrawn: (why) => `Von OVS zurückgezogen: ${why}`,
    newer: 'Es gibt eine neuere Version.',
    update: 'Aktualisieren',
    // modelStore.page ("Modellseite", on Hugging Face) can stand below it.
    page: 'Mehr zum Modell',
    askTitle: 'Ein noch nicht ausprobiertes Modell installieren?',
    askBody: (name) => `Das Modell ${name} ist für diese Art PC gemacht, aber noch niemand hat es darauf ausprobiert. Wenn es nicht funktioniert, entfernen Sie es einfach wieder. Alles andere bleibt, wie es ist.`,
    install: 'Installieren',
    cancel: 'Abbrechen',
    agentAsks: (client, name, gb) => `${Der(client)} möchte ${name} installieren (${gb}). Auf dieser Art PC hat es noch niemand ausprobiert.`,
    list: (date) => `Liste vom ${date}`,
    leftOut: (x) => (x === 1 ? 'Ein weiteres Modell braucht ein neueres Open VFX Studio.' : `${f.num(x)} weitere Modelle brauchen ein neueres Open VFX Studio.`),
    needsNewer: 'Neue Modelle brauchen ein neueres Open VFX Studio. Die vorhandenen funktionieren weiter.',
    refused: {
      Withdrawn: 'OVS hat dieses Modell zurückgezogen. Es lässt sich nicht mehr installieren.',
      NotTried: 'Dieses Modell hat auf dieser Art PC noch niemand ausprobiert.',
      NoUpdate: 'Es ist auf dem neuesten Stand.',
      RegistryUnavailable: 'Die Liste konnte nicht aktualisiert werden. Die bisherige bleibt.',
    },
  },
}

/** voice.ts: a voice recorded while the timeline plays. */
export const voiceDe: typeof voiceEn = {
  record: 'Stimme aufnehmen',
  which: 'Mikrofon wählen',
  silent: 'Das Video läuft ohne Ton, während Sie sprechen.',
  micGone: 'Das Mikrofon wurde getrennt. Was Sie gesagt haben, bleibt erhalten.',
}

/** said.ts: the search in what is said. */
export const saidDe: typeof saidEn = {
  title: 'Gesagt',
  play: 'Diesen Teil abspielen',
  stop: 'Stoppen',
  noFile: 'Keine Datei mit diesem Namen',
  unheard: (n) => (n === 1 ? '1 Datei noch nicht angehört' : `${n} Dateien noch nicht angehört`),
  listen: 'Sprache finden',
  listening: (n) => (n === 1 ? '1 Datei wird angehört…' : `${n} Dateien werden angehört…`),
}
