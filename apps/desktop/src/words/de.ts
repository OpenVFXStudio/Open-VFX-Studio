// Deutsch: the shell's words. Terms and style: docs/i18n/de.md (Open-VFX-Studio-dev).
import type { ShellWords } from './index.js'

export const de: ShellWords = {
  dialogs: {
    newProject: 'Neues Projekt: Wählen Sie einen leeren Ordner',
    openProject: 'Projekt öffnen',
    importMedia: 'Medien importieren',
    findMedia: 'Wo die Datei jetzt liegt',
    addonFile: 'LoRA-Datei hinzufügen',
    addonFilter: 'LoRA-Dateien (.safetensors)',
    lutFile: 'LUT hinzufügen',
    lutFilter: 'LUT-Dateien (.cube)',
    modelsFolder: 'Modellordner',
    mediaFilter: 'Video, Audio und Bilder',
    allFiles: 'Alle Dateien',
    renderVideo: 'Video exportieren',
    mp4Filter: 'MP4-Video',
    importStyle: 'Stil importieren',
    exportStyle: 'Stil exportieren',
    styleFilter: 'OVS-Stile (.ovsstyle)',
    crashTitle: 'Open VFX Studio wird immer wieder unerwartet beendet',
    crashDetail: 'Der Kern wurde innerhalb einer Minute mehrmals beendet und daher nicht noch einmal gestartet. Ihre Arbeit ist gespeichert. Absturzberichte liegen auf diesem Computer.',
    showCrashReports: 'Absturzberichte',
    quit: 'Beenden',
    coreFailed: 'OVS konnte seinen Kern nicht starten',
    recordingRunning: 'Es läuft eine Aufnahme. Stoppen und speichern?',
    stopAndSave: 'Stoppen und speichern',
    keepRecording: 'Weiter aufnehmen',
    updateUnfinished: 'Das Update wurde nicht abgeschlossen',
    updateUnfinishedDetail: 'OVS hat weiterhin Version {version} und funktioniert wie zuvor.',
    tryAgain: 'Erneut versuchen',
    later: 'Später',
  },
  // The same words as the studio's (apps/studio/src/i18n/de/parts.ts, `closing`).
  closing: {
    ask: { close: 'OVS arbeitet noch. Trotzdem schließen?', update: 'OVS arbeitet noch. Trotzdem aktualisieren?' },
    keep: 'Weiterarbeiten',
    whenDone: { close: 'Danach schließen', update: 'Danach aktualisieren' },
    now: { close: 'Jetzt schließen', update: 'Jetzt aktualisieren' },
    waiting: 'wartet',
    working: 'arbeitet',
    lost: { close: 'Der Fortschritt geht verloren', update: 'Der Fortschritt geht verloren' },
    more: (n) => (n === 1 ? 'und 1 weiterer Auftrag' : `und ${n} weitere Aufträge`),
    unsaved: 'Nicht gespeicherte Änderungen',
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s} s`
      const min = Math.round(s / 60)
      return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ''}`
    },
    renderDone: 'Export fertig',
    renderDoneBody: (length, took) => (length ? `Länge ${length} · hat ${took} gedauert` : `Hat ${took} gedauert`),
    renderFailed: 'Export fehlgeschlagen',
    installDone: 'Installiert',
    installDoneBody: (took) => `Einsatzbereit · hat ${took} gedauert`,
    installFailed: 'Nicht installiert',
    counts: (made, failed) => [made ? `${made} erstellt` : '', failed ? `${failed} fehlgeschlagen` : ''].filter(Boolean).join(', '),
    andMore: (names, n) => `${names} und ${n} ${n === 1 ? 'weiteres' : 'weitere'}`,
    agentDone: 'Der Agent ist fertig',
    agentFailed: 'Der Agent wurde durch einen Fehler gestoppt',
    agentAsks: 'Der Agent wartet auf Ihre Antwort',
    answer: 'Antworten Sie in OVS.',
    test: 'Benachrichtigungen funktionieren',
    testBody: 'OVS sagt Ihnen hier, wenn etwas fertig ist.',
    disk: 'Der Datenträger ist voll.',
    memory: 'Der Speicher der Grafikkarte ist voll.',
    network: 'Die Internetverbindung wurde unterbrochen.',
    why: 'Den Grund sehen Sie in OVS.',
    showInFolder: 'Ordner öffnen',
  },
  installer: {
    deleteModels: 'Auch die KI-Modelle löschen, die Open VFX Studio heruntergeladen hat, und deren Python?',
    deleteMade: 'Auch löschen, was Ihr Agent für Modelle erstellt hat, und die Add-ons, die Sie aus eigenen Dateien hinzugefügt haben? Beides lässt sich nicht noch einmal herunterladen.',
    modelsStayed: 'Diese wurden nicht gelöscht:',
  },
}
