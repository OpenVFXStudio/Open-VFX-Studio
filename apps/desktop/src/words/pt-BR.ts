// Português (Brasil): the shell's words. Terms and style: docs/i18n/pt-BR.md of Open-VFX-Studio-dev.
import type { ShellWords } from './index.js'

const things = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`

export const ptBR: ShellWords = {
  dialogs: {
    newProject: 'Novo projeto: escolha uma pasta vazia',
    openProject: 'Abrir projeto',
    importMedia: 'Importar mídia',
    findMedia: 'Onde o arquivo está agora',
    addonFile: 'Adicionar um arquivo LoRA',
    addonFilter: 'Arquivos LoRA (.safetensors)',
    subtitleFile: 'Importar legendas',
    subtitlesTo: 'Salvar como legendas',
    subtitleFilter: 'Legendas (.srt, .vtt)',
    lutFile: 'Adicionar um LUT',
    modelsFolder: 'Pasta dos modelos',
    lutFilter: 'Arquivos LUT (.cube)',
    mediaFilter: 'Vídeo, áudio e imagens',
    allFiles: 'Todos os arquivos',
    renderVideo: 'Exportar vídeo',
    mp4Filter: 'Vídeo MP4',
    importStyle: 'Importar um estilo',
    exportStyle: 'Exportar o estilo',
    styleFilter: 'Estilos do OVS (.ovsstyle)',
    crashTitle: 'O Open VFX Studio continua fechando inesperadamente',
    crashDetail: 'O núcleo parou várias vezes em um minuto, então não foi iniciado de novo. Seu trabalho está salvo. Os relatórios de falhas ficam neste computador.',
    showCrashReports: 'Relatórios de falhas',
    quit: 'Sair',
    coreFailed: 'O OVS não conseguiu iniciar o núcleo',
    recordingRunning: 'Há uma gravação em andamento. Parar e salvar?',
    stopAndSave: 'Parar e salvar',
    keepRecording: 'Continuar gravando',
    updateUnfinished: 'A atualização não terminou',
    updateUnfinishedDetail: 'O OVS continua na versão {version} e funciona como antes.',
    tryAgain: 'Tentar de novo',
    later: 'Mais tarde',
  },
  // The same words as the studio's (apps/studio/src/i18n/pt-BR/parts.ts, `closing`).
  closing: {
    ask: { close: 'Ainda há trabalho em andamento. Fechar mesmo assim?', update: 'Ainda há trabalho em andamento. Atualizar mesmo assim?' },
    keep: 'Continuar trabalhando',
    whenDone: { close: 'Fechar ao terminar', update: 'Atualizar ao terminar' },
    now: { close: 'Fechar mesmo assim', update: 'Atualizar mesmo assim' },
    waiting: 'na fila',
    working: 'trabalhando',
    lost: { close: 'Ao fechar, o progresso se perde', update: 'Ao atualizar, o progresso se perde' },
    more: (n) => `e mais ${n}`,
    unsaved: 'Alterações não salvas',
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s} s`
      const min = Math.round(s / 60)
      return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ''}`
    },
    renderDone: 'Exportação concluída',
    renderDoneBody: (length, took) => (length ? `${length} de duração · levou ${took}` : `Levou ${took}`),
    renderFailed: 'A exportação falhou',
    installDone: 'Instalado',
    installDoneBody: (took) => `Pronto para usar · levou ${took}`,
    installFailed: 'Não instalado',
    counts: (made, failed) => [made ? things(made, 'resultado pronto', 'resultados prontos') : '', failed ? things(failed, 'falhou', 'falharam') : ''].filter(Boolean).join(', '),
    andMore: (names, n) => `${names} e mais ${n}`,
    agentDone: 'O agente terminou',
    agentFailed: 'O agente parou com um erro',
    agentAsks: 'O agente espera sua resposta',
    answer: 'Responda no OVS.',
    test: 'As notificações funcionam',
    testBody: 'O OVS avisa você aqui quando um trabalho termina.',
    disk: 'O disco está cheio.',
    memory: 'A placa de vídeo ficou sem memória.',
    network: 'A conexão com a internet falhou.',
    why: 'Abra o OVS para ver o motivo.',
    showInFolder: 'Abrir pasta',
  },
  installer: {
    deleteModels: 'Excluir também os modelos de IA que o Open VFX Studio baixou e o Python deles?',
    deleteMade: 'Excluir também os complementos que você adicionou dos seus próprios arquivos e o que seu agente criou para os modelos? Nada disso pode ser baixado de novo.',
    modelsStayed: 'Isto não foi excluído:',
  },
}
