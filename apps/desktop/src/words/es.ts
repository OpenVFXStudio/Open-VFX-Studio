// Español: the shell's own words. Terms and style: docs/i18n/es.md (Open-VFX-Studio-dev). The question before closing says the same as the
// studio's (apps/studio/src/i18n/es/parts.ts, `closing`): change both.
import type { ShellWords } from './index.js'

export const es: ShellWords = {
  dialogs: {
    newProject: 'Nuevo proyecto: elige una carpeta vacía',
    openProject: 'Abrir proyecto',
    importMedia: 'Importar medios',
    findMedia: 'Dónde está ahora el archivo',
    addonFile: 'Añadir un archivo LoRA',
    addonFilter: 'Archivos LoRA (.safetensors)',
    lutFile: 'Añadir un LUT',
    lutFilter: 'Archivos LUT (.cube)',
    modelsFolder: 'Carpeta de modelos',
    mediaFilter: 'Video, audio e imágenes',
    allFiles: 'Todos los archivos',
    renderVideo: 'Exportar video',
    mp4Filter: 'Video MP4',
    importStyle: 'Importar un estilo',
    exportStyle: 'Exportar el estilo',
    styleFilter: 'Estilos de OVS (.ovsstyle)',
    crashTitle: 'Open VFX Studio se cierra una y otra vez de forma inesperada',
    crashDetail: 'Su núcleo se detuvo varias veces en un minuto, así que no se volvió a iniciar. Tu trabajo está guardado. Los informes de error quedan en este equipo.',
    showCrashReports: 'Informes de error',
    quit: 'Salir',
    coreFailed: 'OVS no pudo iniciar su núcleo',
    recordingRunning: 'Hay una grabación en curso. ¿Detenerla y guardarla?',
    stopAndSave: 'Detener y guardar',
    keepRecording: 'Seguir grabando',
    updateUnfinished: 'La actualización no terminó',
    updateUnfinishedDetail: 'OVS sigue en la versión {version} y funciona como antes.',
    tryAgain: 'Reintentar',
    later: 'Más tarde',
  },
  closing: {
    ask: { close: 'Aún hay tareas en curso. ¿Cerrar igualmente?', update: 'Aún hay tareas en curso. ¿Actualizar igualmente?' },
    keep: 'Seguir trabajando',
    whenDone: { close: 'Cerrar al terminar', update: 'Actualizar al terminar' },
    now: { close: 'Cerrar igualmente', update: 'Actualizar igualmente' },
    waiting: 'en espera',
    working: 'en curso',
    lost: { close: 'Al cerrar se pierde el avance', update: 'Al actualizar se pierde el avance' },
    more: (n) => `y ${n} más`,
    unsaved: 'Cambios sin guardar',
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s} s`
      const min = Math.round(s / 60)
      return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ''}`
    },
    renderDone: 'Exportación terminada',
    renderDoneBody: (length, took) => (length ? `Dura ${length} · tardó ${took}` : `Tardó ${took}`),
    renderFailed: 'La exportación falló',
    installDone: 'Instalado',
    installDoneBody: (took) => `Listo para usar · tardó ${took}`,
    installFailed: 'No se instaló',
    counts: (made, failed) => [made ? `${made} ${made === 1 ? 'creado' : 'creados'}` : '', failed ? `${failed} ${failed === 1 ? 'fallido' : 'fallidos'}` : ''].filter(Boolean).join(', '),
    andMore: (names, n) => `${names} y ${n} más`,
    agentDone: 'El agente terminó',
    agentFailed: 'El agente se detuvo por un error',
    agentAsks: 'El agente espera tu respuesta',
    answer: 'Responde en OVS.',
    test: 'Las notificaciones funcionan',
    testBody: 'OVS te avisa aquí cuando terminan las tareas.',
    disk: 'El disco está lleno.',
    memory: 'La tarjeta gráfica se quedó sin memoria.',
    network: 'Falló la conexión a internet.',
    why: 'Abre OVS para ver el motivo.',
    showInFolder: 'Abrir carpeta',
  },
  installer: {
    deleteModels: '¿Eliminar también los modelos de IA que descargó Open VFX Studio y el Python que instaló para ellos?',
    deleteMade: '¿Eliminar también los complementos que añadiste desde tus propios archivos y lo que hizo tu agente para los modelos? No se pueden volver a descargar.',
    modelsStayed: 'Esto no se eliminó:',
  },
}
