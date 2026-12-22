// Whether this is a packaged app or a run from the source. Everything asks here, not `app.isPackaged` (identity.ts says why).
import { app } from 'electron'
import { packagedApp } from './identity.js'

export const isPackaged = (): boolean => packagedApp(app.isPackaged, process.defaultApp)
