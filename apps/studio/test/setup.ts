// jsdom's window is 1024 px wide, where the editor's library is only its rail (workspace/state.ts, NARROW). Tests see a
// window wide enough for all of it; a test of the narrow one sets its own width.
if (typeof window !== 'undefined') Object.defineProperty(window, 'innerWidth', { configurable: true, writable: true, value: 1600 })
