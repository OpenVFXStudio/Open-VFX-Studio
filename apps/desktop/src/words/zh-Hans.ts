// 简体中文: the shell's words. Terms and rules: docs/i18n/zh-Hans.md (Open-VFX-Studio-dev).
import type { ShellWords } from './index.js'

export const zhHans: ShellWords = {
  dialogs: {
    newProject: '新建项目：选择一个空文件夹',
    openProject: '打开项目',
    importMedia: '导入媒体',
    findMedia: '文件现在的位置',
    addonFile: '添加 LoRA 文件',
    addonFilter: 'LoRA 文件 (.safetensors)',
    lutFile: '添加 LUT',
    lutFilter: 'LUT 文件 (.cube)',
    mediaFilter: '视频、音频和图片',
    allFiles: '所有文件',
    renderVideo: '导出视频',
    mp4Filter: 'MP4 视频',
    importStyle: '导入风格',
    exportStyle: '导出风格',
    styleFilter: 'OVS 风格 (.ovsstyle)',
    crashTitle: 'Open VFX Studio 多次意外关闭',
    crashDetail: '核心在一分钟内多次停止，因此没有再次启动。你的工作已保存。崩溃报告保存在这台电脑上。',
    showCrashReports: '崩溃报告',
    quit: '退出',
    coreFailed: 'OVS 无法启动核心',
    recordingRunning: '正在录制。停止并保存吗？',
    stopAndSave: '停止并保存',
    keepRecording: '继续录制',
    updateUnfinished: '更新没有完成',
    updateUnfinishedDetail: 'OVS 仍是版本 {version}，可以照常使用。',
    tryAgain: '重试',
    later: '稍后',
  },
  closing: {
    ask: { close: '任务还在进行。仍要关闭吗？', update: '任务还在进行。仍要更新吗？' },
    keep: '继续工作',
    whenDone: { close: '完成后关闭', update: '完成后更新' },
    now: { close: '仍要关闭', update: '仍要更新' },
    waiting: '等待中',
    working: '进行中',
    lost: { close: '关闭后进度会丢失', update: '更新后进度会丢失' },
    more: (n) => `还有 ${n} 项`,
  },
  notes: {
    took: (ms) => {
      const s = Math.round(ms / 1000)
      if (s < 90) return `${s} 秒`
      const min = Math.round(s / 60)
      return min < 60 ? `${min} 分钟` : `${Math.floor(min / 60)} 小时${min % 60 ? ` ${min % 60} 分钟` : ''}`
    },
    renderDone: '导出完成',
    renderDoneBody: (length, took) => (length ? `时长 ${length} · 用时 ${took}` : `用时 ${took}`),
    renderFailed: '导出失败',
    installDone: '安装完成',
    installDoneBody: (took) => `可以使用了 · 用时 ${took}`,
    installFailed: '安装失败',
    counts: (made, failed) => [made ? `已生成 ${made} 个` : '', failed ? `失败 ${failed} 个` : ''].filter(Boolean).join('，'),
    andMore: (names, n) => `${names}，还有 ${n} 个`,
    agentDone: '智能体已完成',
    agentFailed: '智能体出错并停止了',
    agentAsks: '智能体在等你回答',
    answer: '请在 OVS 中回答。',
    test: '通知可以正常显示',
    testBody: '任务完成后，OVS 会在这里通知你。',
    disk: '磁盘已满。',
    memory: '显存不足。',
    network: '网络连接失败。',
    why: '打开 OVS 查看原因。',
    showInFolder: '打开文件夹',
  },
  installer: {
    deleteModels: '同时删除 Open VFX Studio 下载的 AI 模型吗？',
  },
}
