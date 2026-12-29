// Português (Brasil): the parts of the dictionary that stand in files of their own in English (words.ts, cuts.ts, project.ts,
// alerts.ts, own.ts, needs.ts, noise.ts, spoken.ts, track.ts, filters.ts, collection.ts). Terms and style: docs/i18n/pt-BR.md of Open-VFX-Studio-dev.
import type { alertsEn } from '../alerts'
import type { collectionEn } from '../collection'
import type { cutsEn } from '../cuts'
import type { filtersEn } from '../filters'
import type { Messages } from '../en'
import { formatsOf } from '../intl'
import type { needsEn } from '../needs'
import type { noiseEn, noiseJobsEn } from '../noise'
import type { projectEn } from '../project'
import type { spokenEn } from '../spoken'
import type { trackEn, trackErrorsEn, trackJobsEn } from '../track'
import type { wordsEn } from '../words'
import type { pausesEn } from '../pauses'
import type { saidEn } from '../said'
import type { voiceEn } from '../voice'

const f = formatsOf('pt-BR')
/** "1 legenda", "3 legendas", "0 legendas". */
const n = (x: number, one: string, other: string): string => `${f.num(x, 0)} ${x === 0 ? other : f.count(x, { one, other })}`
/** An agent at the start of a sentence: "O agente" when it has no name of its own, else its name, which takes no article. */
export const who = (name: string): string => (/^(o )?agente$/i.test(name) ? 'O agente' : name)

export const wordsPtBR: typeof wordsEn = {
  captions: 'Legendas',
  list: 'Linhas de legenda',
  allTracks: 'Todas as trilhas',
  track: (name) => `Trilha de legenda: ${name}`,
  newTrack: 'Nova trilha de legenda',
  count: (lines) => n(lines, 'linha', 'linhas'),
  found: (lines, all) => `${f.num(lines, 0)} de ${f.num(all, 0)}`,
  add: 'Adicionar linha',
  addHint: 'Adicionar uma linha no indicador de reprodução',
  more: 'Mais',
  empty: 'Ainda não há legendas.',
  speech: {
    name: 'Pela fala',
    needs: 'Pela fala (precisa de um modelo)',
    whole: 'Transcreve o que é dito na linha do tempo',
    chosen: (clips) => (clips === 1 ? 'Transcreve o que é dito no clipe selecionado' : `Transcreve o que é dito nos ${clips} clipes selecionados`),
    silent: 'Nenhum clipe da linha do tempo tem som',
    writing: 'Criando legendas…',
    nothing: 'Nenhuma fala encontrada, então nenhuma legenda foi adicionada.',
    typed: (lines) => `Aqui há ${lines === 1 ? '1 linha escrita ou alterada' : `${lines} linhas escritas ou alteradas`} à mão.`,
  },
  emptyTrack: 'Ainda não há linhas nesta trilha.',
  nothingFound: 'Nenhuma linha tem essas palavras.',
  search: 'Buscar nas legendas',
  matchCase: 'Diferenciar maiúsculas',
  replace: 'Substituir',
  replaceWith: 'Substituir por',
  replaceAll: 'Substituir tudo',
  replaced: (lines) => `${n(lines, 'linha alterada', 'linhas alteradas')}.`,
  closeSearch: 'Limpar a busca',
  text: 'Texto da legenda',
  start: 'Início',
  end: 'Fim',
  split: 'Dividir no cursor de texto',
  join: 'Juntar com a próxima linha',
  remove: 'Excluir…',
  removeOnly: (lines) => (lines === 1 ? 'Excluir só a legenda' : `Excluir só ${n(lines, 'legenda', 'legendas')}`),
  cutOut: 'Cortar do vídeo…',
  cut: {
    title: 'Cortar do vídeo',
    what: (time: string) => `${time} de vídeo sai, e o que vem depois avança.`,
    tracks: 'De onde será cortado',
    goes: (whole, part, captions) => f.list([whole && (captions ? n(whole, 'linha sai', 'linhas saem') : n(whole, 'clipe sai', 'clipes saem')), part && (captions ? n(part, 'fica mais curta', 'ficam mais curtas') : n(part, 'fica mais curto', 'ficam mais curtos'))].filter((x): x is string => !!x)),
    seconds: (s) => `${f.num(s, 2)} s`,
    stays: 'Fica como está',
    locked: 'Bloqueada, fica como está',
    more: (lines) => `e mais ${n(lines, 'linha', 'linhas')}`,
    go: 'Cortar',
    done: (time) => `Trecho de ${time} cortado do vídeo.`,
  },
  look: {
    title: 'Aparência',
    appliesTo: 'Aplicar a',
    track: 'Trilha inteira',
    lines: (x) => (x === 1 ? 'Esta linha' : n(x, 'linha', 'linhas')),
    locked: 'Esta trilha está bloqueada.',
    asTrack: 'Igual à trilha',
    presets: { clean: 'Limpa', soft: 'Suave', box: 'Caixa', card: 'Cartão', big: 'Grande', yellow: 'Amarela' },
    words: 'Texto',
    font: 'Fonte',
    size: 'Tamanho',
    weight: 'Peso',
    color: 'Cor',
    outline: 'Contorno',
    outlineColor: 'Cor do contorno',
    shadow: 'Sombra',
    box: 'Fundo',
    background: 'Mostrar',
    boxColor: 'Cor do fundo',
    backgroundOpacity: 'Opacidade',
    position: 'Posição',
    place: 'Lugar',
    places: { top: 'Em cima', middle: 'No meio', bottom: 'Embaixo' },
    align: 'Alinhar',
    aligns: { left: 'Esquerda', center: 'Centro', right: 'Direita' },
    dx: 'À direita',
    dy: 'Abaixo',
    width: 'Largura da linha',
  },
  texts: {
    title: 'Títulos',
    fields: 'Ajustes do texto',
    add: (name) => `Adicionar: ${name}`,
    addHint: 'Adicionar no indicador de reprodução',
    hint: 'Arraste para a linha do tempo ou clique duas vezes.',
    failed: 'Não foi possível ler os títulos. Reinicie o OVS para tentar de novo.',
    notAdded: (why) => `O título não foi adicionado. ${why}`,
    seconds: 's',
    newLine: 'Shift+Enter: nova linha',
    places: { 'top-left': 'Em cima à esquerda', 'top-center': 'Em cima', 'top-right': 'Em cima à direita', 'middle-left': 'À esquerda', 'middle-center': 'No meio', 'middle-right': 'À direita', 'bottom-left': 'Embaixo à esquerda', 'bottom-center': 'Embaixo', 'bottom-right': 'Embaixo à direita' },
  },
  shift: 'Deslocar linhas no tempo…',
  shiftTitle: 'Deslocar linhas no tempo',
  shiftBy: 'Quanto (segundos)',
  shiftHint: 'Mais tarde: 0,5. Mais cedo: -0,5',
  shiftWhich: 'Linhas',
  shiftScope: { chosen: 'Linhas selecionadas', later: 'Esta linha e todas as seguintes', all: 'Todas as linhas exibidas' },
  shiftGo: 'Deslocar',
  close: 'Fechar',
  noRoom: 'Não há espaço para uma linha aqui.',
  timesHeld: 'A linha termina onde a próxima começa ou começa onde a anterior termina.',
  badTime: 'Escreva o tempo como 12,5 ou 1:02,5.',
  splitWhere: 'Primeiro coloque o cursor de texto entre duas palavras.',
  lineLabel: (start, text) => `${start} ${text}`,
  edits: { splitLine: 'Dividir legenda', joinLine: 'Juntar legendas', replaceText: 'Substituir nas legendas', shiftLines: 'Deslocar legendas', cutWords: 'Cortar do vídeo', captionLook: 'Aparência das legendas', textFields: 'Ajustes do texto', addText: 'Adicionar título' },
}

export const cutsPtBR: typeof cutsEn = {
  describeHint: 'Diga ao agente o que ela deve fazer',
  title: 'Transições',
  rail: 'Transições',
  one: 'Transição',
  soundOne: 'Crossfade de áudio',
  fades: 'Fades',
  kinds: { dissolve: 'Dissolução', dip: 'Fade por cor', push: 'Empurrão', wipe: 'Cortina', zoom: 'Zoom', whip: 'Chicote' },
  about: {
    dissolve: 'Uma imagem se funde com a próxima',
    dip: 'Passa por uma cor e volta',
    push: 'A próxima imagem empurra esta para fora',
    wipe: 'Uma borda revela a próxima imagem',
    zoom: 'Avança rápido e sai na próxima imagem',
    whip: 'Um giro rápido e desfocado até a próxima imagem',
  },
  settings: { color: 'Cor', direction: 'Direção', softness: 'Suavidade', amount: 'Intensidade', blur: 'Desfoque' },
  directions: { left: 'Esquerda', right: 'Direita', up: 'Para cima', down: 'Para baixo', 'up-left': 'Para cima à esquerda', 'up-right': 'Para cima à direita', 'down-left': 'Para baixo à esquerda', 'down-right': 'Para baixo à direita' },
  kind: 'Tipo',
  length: 'Duração',
  seconds: 's',
  place: 'Lugar',
  align: { end: 'Antes', center: 'Centro', start: 'Depois' },
  sound: 'Fazer crossfade do áudio',
  fadeIn: 'Fade in',
  fadeOut: 'Fade out',
  fadeTag: (dir, time) => `${dir === 'in' ? 'Fade in' : 'Fade out'} ${time}`,
  remove: 'Remover transição',
  several: (count) => `${n(count, 'transição selecionada', 'transições selecionadas')}: a alteração vale para todas`,
  between: (from, to) => `${from} → ${to}`,
  shortened: (time) => `Nos clipes só cabe ${time}.`,
  heldBoth: (a, b) => `Não há mais imagem além do corte: os clipes ficam parados por ${a} s e ${b} s.`,
  heldFrom: (a) => `Não há mais imagem depois do primeiro clipe: ele fica parado por ${a} s.`,
  heldTo: (b) => `Não há mais imagem antes do segundo clipe: ele fica parado por ${b} s.`,
  holds: (still, of) =>
    of === 1
      ? 'Um clipe não tem mais imagem além do corte, então o quadro da borda fica parado. Apare o clipe para sobrar imagem.'
      : `Em ${f.num(still, 0)} de ${n(of, 'corte', 'cortes')}, um clipe não tem mais imagem, então o quadro da borda fica parado.`,
  notOnScenes: 'Esta transição não funciona com cenas; aqui ela vira uma dissolução.',
  noCut: 'Não há corte aqui. Para uma transição, dois clipes precisam se encostar.',
  locked: 'Esta trilha está bloqueada. Desbloqueie-a para alterar as transições.',
  menu: 'Ações para este corte',
  asDefault: 'Usar como padrão',
  isDefault: 'Padrão',
  openSettings: 'Ajustes',
  hint: 'Arraste uma até um corte na linha do tempo',
  addTo: (count) => (count === 1 ? 'Adicionar ao corte' : `Adicionar a ${n(count, 'corte selecionado', 'cortes selecionados')}`),
  add: (name) => `Adicionar: ${name}`,
  pages: 'Feitas para você',
  describe: 'Criar com o agente',
  example: 'Ex.: rasga como papel',
  describeDraft: (times) => `Crie uma nova página de transição e coloque no corte em ${times}: `,
  edit: { transition: 'Transição', transitionOff: 'Remover transição', fade: 'Fade' },
}

export const projectPtBR: typeof projectEn = {
  openFolder: 'Abrir pasta',
  size: 'Tamanho',
  shapes: { '16:9': 'Paisagem', '9:16': 'Vertical (Shorts, Reels)', '1:1': 'Quadrado', '4:5': 'Retrato (Instagram)', '21:9': 'Largo, como no cinema' },
  width: 'Largura em pixels',
  height: 'Altura em pixels',
  apply: 'Aplicar',
  range: 'Números inteiros de 16 a 8192.',
  frameRate: 'Taxa de quadros',
  rateFixed: 'Só enquanto todas as linhas do tempo estão vazias.',
}

export const alertsPtBR: typeof alertsEn = {
  closing: {
    ask: { close: 'Ainda há trabalho em andamento. Fechar mesmo assim?', update: 'Ainda há trabalho em andamento. Atualizar mesmo assim?' },
    done: 'O trabalho terminou.',
    keep: 'Continuar trabalhando',
    whenDone: { close: 'Fechar ao terminar', update: 'Atualizar ao terminar' },
    now: { close: 'Fechar mesmo assim', update: 'Atualizar mesmo assim' },
    go: { close: 'Fechar o OVS', update: 'Atualizar agora' },
    waiting: 'na fila',
    working: 'trabalhando',
    lost: { close: 'Ao fechar, o progresso se perde', update: 'Ao atualizar, o progresso se perde' },
    more: (x) => `e mais ${f.num(x, 0)}`,
    region: 'Fechar ao terminar',
    strip: { close: 'O OVS fecha quando o trabalho terminar', update: 'O OVS atualiza quando o trabalho terminar' },
    keepOpen: 'Manter aberto',
    stayed: (names) => `O OVS continuou aberto. Isto não terminou: ${names}`,
    stayedCore: 'O OVS continuou aberto: o núcleo parou, então o trabalho não terminou.',
    dismiss: 'Dispensar',
  },
  notify: {
    section: 'Notificações',
    on: 'Mostrar notificações',
    onHint: 'Quando um trabalho de 10 segundos ou mais termina enquanto você está em outra janela.',
    which: 'Notificar sobre',
    kinds: { renders: 'Exportações', made: 'O que foi criado com IA', installs: 'Instalações', agent: 'O agente: terminou ou espera uma resposta' },
    sound: 'Som',
    mute: 'Silenciar',
    muteFor: { off: 'Desativado', hour: '1 hora', morning: 'Até amanhã cedo', always: 'Até eu reativar' },
    mutedUntil: (when) => `Silenciadas até ${when}`,
    muted: 'Silenciadas',
    turnOn: 'Reativar',
    bell: 'Silenciar notificações',
    test: 'Enviar teste',
    windowsOff: 'As notificações do OVS estão desativadas no Windows.',
    openWindows: 'Abrir configurações',
    dev: 'Esta execução a partir do código-fonte não envia notificações.',
    desktopOnly: 'As notificações funcionam no aplicativo para computador.',
  },
}

export const needsPtBR: typeof needsEn = {
  mark: 'Falta modelo',
  markOf: (tool) => `${tool}: falta um modelo`,
  title: (tool) => `“${tool}” precisa de um modelo`,
  kind: {
    segment: 'Um modelo que contorna o que você aponta e acompanha o contorno.',
    'cut-out': 'Um modelo que recorta pessoas de um vídeo.',
    detect: 'Um modelo que encontra coisas a partir de palavras.',
    'remove-object': 'Um modelo que apaga um objeto e preenche o lugar dele.',
    'upscale-video': 'Um modelo que amplia um vídeo e dá mais detalhes a ele.',
    'frames-between': 'Um modelo que desenha os quadros entre dois quadros.',
    'speech-to-text': 'Um modelo que transcreve falas.',
    depth: 'Um modelo que cria um mapa de profundidade.',
    pose: 'Um modelo que encontra as articulações do corpo.',
    'pose-whole-body': 'Um modelo que encontra pontos do corpo, das mãos e do rosto.',
    'track-points': 'Um modelo que rastreia pontos em um vídeo.',
    'clean-sound': 'Um modelo que remove o ruído da fala.',
  },
  kindOther: 'Um modelo que faz esta tarefa.',
  ask: 'Pedir ao agente',
  connect: 'Conectar agente',
  library: 'Biblioteca de modelos',
  close: 'Fechar',
  reading: 'Buscando na biblioteca de modelos…',
  request: (name, id, job, tool, project) =>
    `Para usar “${tool}” no projeto “${project}”, preciso de um modelo para a tarefa “${job}”. A biblioteca de modelos tem ${name} (${id}): instale esse, ou outro da coleção do próprio OVS se rodar melhor neste PC. Antes, me diga o tamanho e a licença.`,
  requestFind: (kind, job, tool, project, pc) =>
    `Para usar “${tool}” no projeto “${project}”, preciso disto: ${kind} O nome da tarefa é “${job}”. Procure primeiro na coleção de modelos do próprio OVS (find_models). Se nenhum de lá rodar neste PC (${pc}), encontre outro, me diga qual é, o tamanho e a licença, e depois faça-o funcionar com write_model. O que ele recebe e o que deve devolver está em get_guide("models"), "A model for one of OVS's tools".`,
  older: (list) => `Já instalado, mas de antes desta função: ${list}. Seu agente precisa reconectar o modelo para o OVS usá-lo aqui.`,
  requestOlder: (ids, job) =>
    `Já instalado: ${ids}. Foi conectado antes de a tarefa “${job}” ter regras, então o OVS não consegue usá-lo aqui. Se algum deles servir para este PC, não procure outro modelo: reescreva a conexão dele para “${job}” com write_model, com o mesmo id.`,
  noGpu: 'sem placa de vídeo que o OVS possa usar',
}

export const noisePtBR: typeof noiseEn = {
  title: 'Ruído',
  remove: 'Remover ruído',
  removeHint: 'Mantém as vozes e tira o resto: trânsito, vento, digitação, gente ao fundo.',
  notCleaned: 'O ruído de parte deste clipe ainda não foi removido. Você ouve essa parte como foi gravada.',
  exportNotCleaned: 'Um clipe tem uma parte com ruído ainda não removido. Na aba Áudio dele, clique em Remover ruído ou redefina as ferramentas de ruído.',
  keep: 'Vozes a manter',
  everyVoice: 'Todas as vozes',
  mainVoice: 'Voz principal',
  redo: 'Fazer de novo',
  redoHint: (model) => `O ruído foi removido com outro modelo. Fazer de novo com ${model}`,
  onTrackHint: 'Remove do mesmo jeito o ruído de todos os clipes desta trilha',
  humHint: 'Para ruído constante: zumbido e chiado.',
  unsteady: 'O ruído deste clipe vai e vem. Para isso, use Remover ruído.',
  before: 'Antes',
  beforeHint: 'Reproduz o clipe sem as ferramentas de ruído até você clicar de novo',
}
export const noiseJobsPtBR: typeof noiseJobsEn = { 'clean-sound': (s) => `Remover ruído: ${s}` }

export const spokenPtBR: typeof spokenEn = {
  title: 'Palavra falada',
  shows: 'Destaque',
  ways: { none: 'Não', color: 'Cor', box: 'Caixa', size: 'Tamanho' },
  color: 'Cor',
  reveal: 'Uma a uma',
  presets: { lit: 'Acesa', wordBox: 'Marca-texto', pop: 'Pulsante' },
  missing: (lines) => `${n(lines, 'linha não tem', 'linhas não têm')} o tempo das palavras.`,
  even: 'Distribuir por igual',
  evenHint: 'Pelo tamanho de cada palavra',
  sound: 'Pelo áudio',
  soundHint: (model) => `${model} ouve e descobre quando cada palavra é dita`,
  edit: 'Tempo das palavras',
}

export const trackPtBR: typeof trackEn = {
  steady: {
    title: 'Estabilização',
    hint: 'Tira o tremor de um vídeo filmado com a câmera na mão.',
    go: 'Estabilizar',
    amount: 'Intensidade',
    remove: 'Remover',
    measuring: (percent) => `Medindo o tremor, ${percent}`,
    cancel: 'Cancelar',
    zoom: (percent) => `Ampliado em ${percent} para as bordas não aparecerem.`,
    preparing: 'Estabilizando…',
    shownUnsteady: 'Sem estabilização',
    shownUnsteadyWhy: 'Não foi possível criar a prévia. Na exportação, o vídeo sai estabilizado.',
  },
  follow: {
    title: 'Rastreamento',
    hint: 'Prende isto a algo que se move no vídeo de baixo.',
    object: 'Rastrear objeto',
    area: 'Rastrear área',
    also: 'Incluir',
    size: 'Tamanho',
    turn: 'Rotação',
    why: {
      object: 'Seus modelos encontram e rastreiam o objeto, mesmo depois de ele ficar escondido',
      area: 'Rastreia os detalhes da imagem em um ponto, sem modelo',
      size: 'Aumenta e diminui junto',
      turn: 'Gira junto',
    },
    point: 'Clique no que quer rastrear ou arraste uma caixa em volta.',
    following: (percent) => `Rastreando, ${percent}`,
    done: 'Rastreamento concluído.',
    keptUpTo: (time) => `O rastreamento se perdeu em ${time}. A parte anterior foi mantida.`,
    keptFrom: (time) => `O rastreamento só funcionou a partir de ${time}. Essa parte foi mantida.`,
    keptBetween: (from, to) => `O rastreamento só funcionou de ${from} a ${to}. Essa parte foi mantida.`,
    objectFinds: 'Com Rastrear objeto, o que se perde é encontrado de novo.',
    notDone: 'Não foi possível rastrear. Escolha outro ponto ou outro momento.',
    failed: {
      NothingToHold: 'Há poucos detalhes nesse ponto. Escolha um com um contorno nítido ou use Rastrear objeto.',
      ObjectNotFollowed: 'O modelo não encontrou o objeto. Escolha um momento em que ele apareça bem.',
      LostAtOnce: 'O rastreamento se perdeu já no quadro seguinte. Escolha uma parte maior.',
      NotThere: 'O clipe mudou nesse meio-tempo. Rastreie de novo.',
    },
  },
}
export const trackErrorsPtBR: typeof trackErrorsEn = {
  NotThere: 'Não há vídeo embaixo neste momento. Leve o indicador de reprodução até onde os dois aparecem.',
  TooLongToFollow: 'É longo demais para rastrear de uma vez. Primeiro corte o clipe para dois minutos ou menos.',
}
export const trackJobsPtBR: typeof trackJobsEn = {
  steady: (s) => `Estabilizar: ${s}`,
  follow: (s) => `Rastrear: ${s}`,
  reframe: (s) => `Reenquadrar: ${s}`,
  'steady-preview': (s) => `Preparar para reprodução: ${s}`,
}

export const filtersPtBR: typeof filtersEn = {
  oneColour: {
    title: 'Só uma cor',
    hint: 'Altera só as partes de cor parecida com a que você escolher.',
    pickWhy: 'Clique na imagem, na cor que deve mudar',
    pickHint: 'Clique na cor que deve mudar. Esc para parar.',
    colour: 'Cor escolhida',
    invertWhy: 'Altera tudo, menos esta cor',
    show: 'Mostrar',
    showWhy: 'Mostrar as partes escolhidas, só na prévia',
    next: 'Agora altere a cor.',
  },
  motionBlur: 'Motion blur',
}

export const collectionPtBR: typeof collectionEn = {
  collection: {
    cap: { 'clean-sound': 'Remoção de ruído', 'track-points': 'Rastreamento de pontos', 'remove-object': 'Remoção de objetos', 'frames-between': 'Câmera lenta fluida' },
    // After "um modelo que …": the subjunctive.
    ask: { 'clean-sound': 'remova o ruído da fala', 'track-points': 'rastreie pontos em vídeos', 'remove-object': 'remova objetos de vídeos', 'frames-between': 'desenhe os quadros entre dois quadros' },
    tried: (work, card, date) => `Testado: ${work} (${card}, ${date})`,
    triedTook: (work, seconds, card, date) => `Testado: ${work}, ${seconds} s (${card}, ${date})`,
    needs: (size) => `Precisa de ${size} de memória da GPU`,
    forThisPc: 'Para este PC',
    withdrawn: (why) => `Retirado pelo OVS: ${why}`,
    newer: 'Há uma versão mais nova.',
    updates: 'Atualizações de modelos',
    hasNew: (name) => `Há uma nova versão de ${name}.`,
    haveNew: (n) => `${n} modelos têm uma nova versão.`,
    updateAll: 'Atualizar tudo',
    update: 'Atualizar',
    page: 'Página do modelo',
    install: 'Instalar',
    testAsk: (name) => `${name} foi instalado. Testar neste PC?`,
    test: 'Testar',
    notNow: 'Agora não',
    testing: 'Teste do modelo',
    works: (name) => `${name} funciona neste PC.`,
    testFailed: (name) => `${name} não funcionou neste PC.`,
    fix: 'Corrigir com o agente',
    fixText: (name, why) => `O modelo ${name} não funciona neste PC. Faça com que funcione aqui. O que o teste disse: ${why}`,
    close: 'Fechar',
    list: (date) => `Lista de ${date}`,
    leftOut: (x) => (x === 1 ? 'Mais um modelo precisa de uma versão mais nova do Open VFX Studio.' : `Mais ${n(x, 'modelo precisa', 'modelos precisam')} de uma versão mais nova do Open VFX Studio.`),
    needsNewer: 'Para ter os modelos novos, atualize o Open VFX Studio. Os que já estão aqui continuam funcionando.',
    refused: {
      Withdrawn: 'O OVS retirou este modelo. Não é mais possível instalá-lo.',
      NoUpdate: 'Já está atualizado.',
      RegistryUnavailable: 'Não foi possível atualizar a lista. A atual continua valendo.',
    },
  },
}

export const ownPtBR: Messages['own'] = {
  effects: {
    'chromatic-aberration': {
      title: 'Aberração cromática',
      about: 'Separa o vermelho e o azul ao longo de um ângulo (0 grau é a direita, 90 é para baixo), como uma lente barata que não foca todas as cores no mesmo ponto.',
      labels: { amount: 'Quantidade (pixels)', angle: 'Ângulo (graus, 0 = direita, 90 = para baixo)' },
    },
    'film-grain': {
      title: 'Granulação de filme',
      about: 'Adiciona um ruído fino que muda a cada quadro, como o grão de um filme antigo.',
      labels: { amount: 'Quantidade', size: 'Tamanho do grão', mono: 'Grão em preto e branco' },
    },
    glitch: {
      title: 'Glitch',
      about: 'Corta a imagem em faixas e empurra algumas para o lado, separando as cores, como um sinal com defeito.',
      labels: { strength: 'Intensidade', blocks: 'Faixas', speed: 'Mudanças por segundo' },
    },
    vignette: {
      title: 'Vinheta',
      about: 'Escurece ou colore os cantos da imagem para manter o olhar no centro.',
      labels: { amount: 'Quantidade', softness: 'Suavidade', color: 'Cor' },
    },
  },
  fields: { color: 'Cor', accent: 'Destaque', font: 'Fonte', size: 'Tamanho', inSec: 'Tempo de entrada', outSec: 'Tempo de saída', place: 'Posição', boxColor: 'Cor da caixa' },
  texts: {
    'text-chapter': {
      title: 'Capítulo',
      fields: { label: 'Rótulo', title: 'Título', background: 'Fundo' },
      props: { label: 'Parte 1', title: 'Como tudo começou' },
    },
    'text-headline': {
      title: 'Manchete',
      fields: { title: 'Manchete', sub: 'Linha de baixo' },
      props: { title: 'A grande ideia', sub: 'O que ela muda para você' },
    },
    'text-hook': {
      title: 'Gancho',
      fields: { text: 'Linhas', accent: 'Caixa da última linha' },
      props: { text: 'Ninguém te conta\nisso sobre\nedição de vídeo' },
    },
    'text-lower-third': {
      title: 'Nome e função',
      fields: { name: 'Nome', role: 'Função', plate: 'Placa', plateColor: 'Cor da placa' },
      props: { name: 'Marina Alves', role: 'Direção de fotografia' },
    },
    'text-plain': {
      title: 'Texto',
      fields: { text: 'Texto', box: 'Caixa' },
      props: { text: 'Escreva algo' },
    },
    'text-quote': {
      title: 'Citação',
      fields: { quote: 'Citação', author: 'Quem disse', shade: 'Escurecer a imagem' },
      props: { quote: 'A simplicidade é o último grau de sofisticação.', author: 'Leonardo da Vinci' },
    },
    'text-tag': {
      title: 'Lugar e hora',
      fields: { where: 'Lugar', when: 'Hora', pin: 'Alfinete' },
      props: { where: 'São Paulo, Brasil', when: '7h40' },
    },
  },
}

/** voice.ts: a voice recorded while the timeline plays. */
export const voicePtBR: typeof voiceEn = {
  record: 'Gravar voz',
  which: 'Escolher microfone',
  silent: 'O vídeo toca sem som enquanto você fala.',
  micGone: 'O microfone foi desconectado. O que você disse está guardado.',
}

/** said.ts: the search in what is said. */
export const saidPtBR: typeof saidEn = {
  title: 'O que foi dito',
  play: 'Reproduzir este trecho',
  stop: 'Parar',
  noFile: 'Nenhum arquivo com esse nome',
  unheard: (n) => (n === 1 ? '1 arquivo ainda não ouvido' : `${n} arquivos ainda não ouvidos`),
  listen: 'Encontrar falas',
  listening: (n) => (n === 1 ? 'Ouvindo 1 arquivo…' : `Ouvindo ${n} arquivos…`),
}

/** pauses.ts: the list of pauses and ums. */
export const pausesPtBR: typeof pausesEn = {
  title: 'Pausas e hesitações',
  where: 'Onde',
  all: 'Tudo',
  clips: 'Clipes selecionados',
  what: 'O quê',
  pauses: 'Pausas',
  ums: 'Hesitações',
  atLeast: 'No mínimo',
  breath: 'Respiro',
  unit: 's',
  every: 'Marcar tudo',
  ticked: (n, time) => `${n} ${n === 1 ? 'marcada' : 'marcadas'} · ${time}`,
  nothing: 'Nada marcado',
  pause: 'Pausa',
  pauseAt: (at, time) => `Pausa em ${at}, ${time}`,
  um: (word, at) => `“${word}” em ${at}`,
  play: (name) => `Reproduzir: ${name}`,
  stop: (name) => `Parar: ${name}`,
  noSound: 'Nada aqui tem som.',
  silent: 'Ninguém fala aqui.',
  none: 'Nenhuma pausa tão longa.',
  noUms: 'Nenhuma encontrada.',
  sounds: 'Sons',
  sound: 'Som',
  soundAt: (at, time) => `Som em ${at}, ${time}`,
  noSounds: 'Nenhum encontrado.',
  missed: 'Algumas hesitações podem faltar. Veja também em Sons.',
  soundsHint: 'Um som sem palavra: uma hesitação, uma respiração, um riso.',
  unheard: (n) => (n === 1 ? '1 arquivo a analisar' : `${n} arquivos a analisar`),
  listen: 'Encontrar hesitações',
  allBreath: 'Nada a cortar: o respiro precisa de tudo.',
  more: (n) => `e mais ${n}`,
  language: 'Idioma',
  words: 'Palavras buscadas',
  wordsHint: 'Separadas por vírgulas',
  reset: 'Redefinir',
  resetHint: 'Volta às palavras iniciais',
}
