// What the core itself says in the chat (panels/agent/said.ts knows its sentences), in every language. `agent`: the
// agent's name, or what the language calls one without a name. `why`: the computer's own words, as they are.
import { Der } from './de/say'
import { El } from './es/say'
import { lead } from './ja/say'
import { who } from './pt-BR/parts'
import { z } from './zh-Hans/space'

const big = (name: string): string => name.charAt(0).toUpperCase() + name.slice(1)

export const chatNotesEn = {
  /** The agent cannot go on from its own memory of this conversation: it is given the conversation to read. */
  memory: (agent: string) => `${big(agent)} no longer has its memory of this conversation, so it reads the conversation again and goes on from there.`,
  /** The person's message, when they send their comments on the video as they are. */
  edits: (n: number) => (n === 1 ? 'Make the edit from my 1 comment.' : `Make the edits from my ${n} comments.`),
  included: (n: number) => (n === 1 ? 'Your 1 comment from the preview was included.' : `Your ${n} comments from the preview were included.`),
  code: (page: string, code: string) => `To sign in, open ${page} and enter this code: ${code}`,
  opened: 'Sign in on the page that opened in your browser.',
  open: (page: string) => `To sign in, open this page: ${page}`,
  notReady: (agent: string) => `${big(agent)} did not get ready in time.`,
  noConversation: (agent: string) => `${big(agent)} did not start a conversation.`,
  notStarted: (agent: string, why: string) => `${big(agent)} could not be started: ${why}`,
  saveKey: 'Save your API key to sign in with it.',
  noCommand: 'The other agent has no start command yet.',
  signInStopped: 'Signing in was stopped.',
  signInUnfinished: 'Signing in was not finished.',
  signInNotStarted: (why: string) => `Signing in could not be started: ${why}`,
}
type Words = typeof chatNotesEn

export const chatNotesKo: Words = {
  memory: (agent) => `${agent}가 이 대화를 기억하지 못해서, 대화 내용을 다시 읽고 이어 가요.`,
  edits: (n) => `코멘트 ${n}개에 적은 대로 고쳐 줘.`,
  included: (n) => `미리보기 코멘트 ${n}개를 함께 보냈어요.`,
  code: (page, code) => `로그인하려면 ${page} 페이지를 열고 이 코드를 입력하세요: ${code}`,
  opened: '브라우저에 열린 페이지에서 로그인하세요.',
  open: (page) => `로그인하려면 이 페이지를 여세요: ${page}`,
  notReady: (agent) => `${agent}가 제시간에 준비되지 않았어요.`,
  noConversation: (agent) => `${agent}가 대화를 시작하지 못했어요.`,
  notStarted: (agent, why) => `${agent}를 시작하지 못했어요: ${why}`,
  saveKey: 'API 키를 저장하면 그 키로 로그인해요.',
  noCommand: '다른 에이전트의 시작 명령어가 아직 없어요.',
  signInStopped: '로그인을 멈췄어요.',
  signInUnfinished: '로그인이 끝나지 않았어요.',
  signInNotStarted: (why) => `로그인을 시작하지 못했어요: ${why}`,
}

export const chatNotesJa: Words = {
  memory: (agent) => `${lead(agent)}はこの会話の記憶を引き継げないため、会話の内容を読み直して続けます。`,
  edits: (n) => `コメント${n}件のとおりに直してください。`,
  included: (n) => `プレビューのコメント${n}件も一緒に送りました。`,
  code: (page, code) => `ログインするには、${page} を開いて次のコードを入力してください: ${code}`,
  opened: 'ブラウザーで開いたページでログインしてください。',
  open: (page) => `ログインするには、次のページを開いてください: ${page}`,
  notReady: (agent) => `${lead(agent)}の準備が時間内に終わりませんでした。`,
  noConversation: (agent) => `${lead(agent)}が会話を始められませんでした。`,
  notStarted: (agent, why) => `${lead(agent)}を起動できませんでした: ${why}`,
  saveKey: 'API キーを保存すると、そのキーでログインします。',
  noCommand: 'ほかのエージェントの起動コマンドがまだありません。',
  signInStopped: 'ログインを中止しました。',
  signInUnfinished: 'ログインが完了しませんでした。',
  signInNotStarted: (why) => `ログインを始められませんでした: ${why}`,
}

export const chatNotesZhHans: Words = {
  memory: (agent) => z`${agent}无法接着这段对话的记忆继续，因此会重新阅读对话内容再继续。`,
  edits: (n) => `请按我的 ${n} 条批注修改。`,
  included: (n) => `已一并发送预览中的 ${n} 条批注。`,
  code: (page, code) => `要登录，请打开 ${page} 并输入此代码：${code}`,
  opened: '请在浏览器中打开的页面上登录。',
  open: (page) => `要登录，请打开此页面：${page}`,
  notReady: (agent) => z`${agent}未能及时准备好。`,
  noConversation: (agent) => z`${agent}未能开始对话。`,
  notStarted: (agent, why) => z`无法启动${agent}：${why}`,
  saveKey: '保存 API 密钥后即可用它登录。',
  noCommand: '另一个智能体还没有启动命令。',
  signInStopped: '登录已停止。',
  signInUnfinished: '登录未完成。',
  signInNotStarted: (why) => `无法开始登录：${why}`,
}

export const chatNotesZhHant: Words = {
  memory: (agent) => `${agent} 無法接續這段對話的記憶，因此會重新閱讀對話內容再繼續。`,
  edits: (n) => `請依照我的 ${n} 則留言修改。`,
  included: (n) => `已一併送出預覽中的 ${n} 則留言。`,
  code: (page, code) => `若要登入，請開啟 ${page} 並輸入此代碼：${code}`,
  opened: '請在瀏覽器中開啟的頁面上登入。',
  open: (page) => `若要登入，請開啟此頁面：${page}`,
  notReady: (agent) => `${agent} 未能及時準備好。`,
  noConversation: (agent) => `${agent} 未能開始對話。`,
  notStarted: (agent, why) => `無法啟動 ${agent}：${why}`,
  saveKey: '儲存 API 金鑰後即可用它登入。',
  noCommand: '另一個 AI 代理還沒有啟動指令。',
  signInStopped: '登入已停止。',
  signInUnfinished: '登入未完成。',
  signInNotStarted: (why) => `無法開始登入：${why}`,
}

export const chatNotesDe: Words = {
  memory: (agent) => `${Der(agent)} kann sich an diese Unterhaltung nicht mehr erinnern, liest sie deshalb noch einmal und macht dann weiter.`,
  edits: (n) => (n === 1 ? 'Setze meinen 1 Kommentar um.' : `Setze meine ${n} Kommentare um.`),
  included: (n) => (n === 1 ? '1 Kommentar aus der Vorschau wurde mitgesendet.' : `${n} Kommentare aus der Vorschau wurden mitgesendet.`),
  code: (page, code) => `Öffnen Sie zum Anmelden ${page} und geben Sie diesen Code ein: ${code}`,
  opened: 'Melden Sie sich auf der Seite an, die sich im Browser geöffnet hat.',
  open: (page) => `Öffnen Sie zum Anmelden diese Seite: ${page}`,
  notReady: (agent) => `${Der(agent)} war nicht rechtzeitig bereit.`,
  noConversation: (agent) => `${Der(agent)} hat keine Unterhaltung begonnen.`,
  notStarted: (agent, why) => `${Der(agent)} konnte nicht gestartet werden: ${why}`,
  saveKey: 'Speichern Sie Ihren API-Schlüssel, um sich damit anzumelden.',
  noCommand: 'Der andere Agent hat noch keinen Startbefehl.',
  signInStopped: 'Die Anmeldung wurde abgebrochen.',
  signInUnfinished: 'Die Anmeldung wurde nicht abgeschlossen.',
  signInNotStarted: (why) => `Die Anmeldung konnte nicht gestartet werden: ${why}`,
}

export const chatNotesFr: Words = {
  memory: (agent) => `${big(agent)} n’a plus cette conversation en mémoire : il la relit, puis continue.`,
  edits: (n) => (n === 1 ? 'Fais la modification de ma remarque (1).' : `Fais les modifications de mes ${n} remarques.`),
  included: (n) => (n === 1 ? '1 remarque de l’aperçu a été jointe.' : `${n} remarques de l’aperçu ont été jointes.`),
  code: (page, code) => `Pour vous connecter, ouvrez ${page} et saisissez ce code : ${code}`,
  opened: 'Connectez-vous sur la page qui s’est ouverte dans votre navigateur.',
  open: (page) => `Pour vous connecter, ouvrez cette page : ${page}`,
  notReady: (agent) => `${big(agent)} n’a pas été prêt à temps.`,
  noConversation: (agent) => `${big(agent)} n’a pas commencé de conversation.`,
  notStarted: (agent, why) => `${big(agent)} n’a pas pu démarrer : ${why}`,
  saveKey: 'Enregistrez votre clé API pour vous connecter avec elle.',
  noCommand: 'L’autre agent n’a pas encore de commande de démarrage.',
  signInStopped: 'La connexion a été arrêtée.',
  signInUnfinished: 'La connexion n’a pas été terminée.',
  signInNotStarted: (why) => `La connexion n’a pas pu commencer : ${why}`,
}

export const chatNotesEs: Words = {
  memory: (agent) => `${El(agent)} ya no recuerda esta conversación, así que la vuelve a leer y sigue desde ahí.`,
  edits: (n) => (n === 1 ? 'Haz el cambio de mi comentario (1).' : `Haz los cambios de mis ${n} comentarios.`),
  included: (n) => (n === 1 ? 'Se incluyó 1 comentario de la vista previa.' : `Se incluyeron ${n} comentarios de la vista previa.`),
  code: (page, code) => `Para iniciar sesión, abre ${page} y escribe este código: ${code}`,
  opened: 'Inicia sesión en la página que se abrió en el navegador.',
  open: (page) => `Para iniciar sesión, abre esta página: ${page}`,
  notReady: (agent) => `${El(agent)} no estuvo listo a tiempo.`,
  noConversation: (agent) => `${El(agent)} no inició ninguna conversación.`,
  notStarted: (agent, why) => `${El(agent)} no se pudo iniciar: ${why}`,
  saveKey: 'Guarda tu clave de API para iniciar sesión con ella.',
  noCommand: 'El otro agente aún no tiene comando de inicio.',
  signInStopped: 'Se detuvo el inicio de sesión.',
  signInUnfinished: 'No se completó el inicio de sesión.',
  signInNotStarted: (why) => `No se pudo empezar a iniciar sesión: ${why}`,
}

export const chatNotesPtBR: Words = {
  memory: (agent) => `${who(agent)} não tem mais esta conversa na memória, então vai lê-la de novo e continuar.`,
  edits: (n) => (n === 1 ? 'Faça a edição do meu comentário (1).' : `Faça as edições dos meus ${n} comentários.`),
  included: (n) => (n === 1 ? '1 comentário da prévia foi incluído.' : `${n} comentários da prévia foram incluídos.`),
  code: (page, code) => `Para fazer login, abra ${page} e digite este código: ${code}`,
  opened: 'Faça login na página que abriu no navegador.',
  open: (page) => `Para fazer login, abra esta página: ${page}`,
  notReady: (agent) => `${who(agent)} não ficou pronto a tempo.`,
  noConversation: (agent) => `${who(agent)} não iniciou uma conversa.`,
  notStarted: (agent, why) => `Não foi possível iniciar ${agent}: ${why}`,
  saveKey: 'Salve sua chave de API para entrar com ela.',
  noCommand: 'O outro agente ainda não tem comando de início.',
  signInStopped: 'O login foi interrompido.',
  signInUnfinished: 'O login não foi concluído.',
  signInNotStarted: (why) => `Não foi possível começar o login: ${why}`,
}
