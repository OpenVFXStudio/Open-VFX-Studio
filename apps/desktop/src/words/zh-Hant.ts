// 繁體中文（台灣）: the shell's words. Style and terms: docs/i18n/zh-Hant.md (Open-VFX-Studio-dev).
import type { ShellWords } from './index.js'

export const zhHant: ShellWords = {
  dialogs: {
    newProject: '新專案：選擇空的資料夾',
    openProject: '開啟專案',
    importMedia: '匯入媒體',
    findMedia: '檔案現在的位置',
    addonFile: '加入 LoRA 檔案',
    addonFilter: 'LoRA 檔案 (.safetensors)',
    lutFile: '加入 LUT',
    lutFilter: 'LUT 檔案 (.cube)',
    mediaFilter: '影片、音訊和圖片',
    allFiles: '所有檔案',
    renderVideo: '匯出影片',
    mp4Filter: 'MP4 影片',
    importStyle: '匯入風格',
    exportStyle: '匯出風格',
    styleFilter: 'OVS 風格 (.ovsstyle)',
    crashTitle: 'Open VFX Studio 一再意外關閉',
    crashDetail: '核心在一分鐘內停止了好幾次，所以沒有再重新啟動。你的作品已儲存。當機報告留在這台電腦上。',
    showCrashReports: '當機報告',
    quit: '結束',
    coreFailed: 'OVS 無法啟動核心',
    recordingRunning: '正在錄製。要停止並儲存嗎？',
    stopAndSave: '停止並儲存',
    keepRecording: '繼續錄製',
    updateUnfinished: '更新沒有完成',
    updateUnfinishedDetail: 'OVS 仍是 {version} 版，可以照常使用。',
    tryAgain: '重試',
    later: '稍後',
  },
  closing: {
    ask: { close: '還有工作在進行，要關閉嗎？', update: '還有工作在進行，要更新嗎？' },
    keep: '繼續工作',
    whenDone: { close: '完成後關閉', update: '完成後更新' },
    now: { close: '仍要關閉', update: '仍要更新' },
    waiting: '等待中',
    working: '進行中',
    lost: { close: '關閉就會失去進度', update: '更新就會失去進度' },
    more: (n) => `還有 ${n} 項`,
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s} 秒`
      const min = Math.round(s / 60)
      return min < 60 ? `${min} 分鐘` : `${Math.floor(min / 60)} 小時${min % 60 ? ` ${min % 60} 分鐘` : ''}`
    },
    renderDone: '匯出完成',
    renderDoneBody: (length, took) => (length ? `長度 ${length} · 花了 ${took}` : `花了 ${took}`),
    renderFailed: '匯出失敗',
    installDone: '安裝完成',
    installDoneBody: (took) => `可以使用了 · 花了 ${took}`,
    installFailed: '安裝失敗',
    counts: (made, failed) => [made ? `完成 ${made} 個` : '', failed ? `失敗 ${failed} 個` : ''].filter(Boolean).join('、'),
    andMore: (names, n) => `${names} 和另外 ${n} 個`,
    agentDone: 'AI 代理完成了工作',
    agentFailed: 'AI 代理發生錯誤而停止',
    agentAsks: 'AI 代理在等你回答',
    answer: '請到 OVS 回答。',
    test: '通知運作正常',
    testBody: '工作完成時，OVS 會在這裡通知你。',
    disk: '磁碟已滿。',
    memory: '顯示卡的記憶體不足。',
    network: '網路連線失敗。',
    why: '開啟 OVS 查看原因。',
    showInFolder: '開啟資料夾',
  },
  installer: {
    deleteModels: '要一併刪除 Open VFX Studio 下載的 AI 模型嗎？',
  },
}
