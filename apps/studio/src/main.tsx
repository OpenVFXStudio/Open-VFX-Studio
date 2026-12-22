import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { App } from './App'
import './styles.css'
import { useStudio } from './store'
import { keepKeysInDialog } from './ui/dialogKeys'
import { watchRanges } from './ui/rangeFill'
import { keepTyped } from './ui/typed'
import { startTheme } from './theme'
import { startLanguage } from './i18n'
import { recorderBridge } from './recorder/bridge'
import { runBrowserRecorder } from './recorder/client'
import { RecorderBar } from './recorder/RecorderBar'

const root = createRoot(document.getElementById('root')!)

if (new URLSearchParams(location.search).get('view') === 'recorder') {
  // The desktop shell's recorder window: only the recording bar. No studio, no live connection, no project load; the
  // page talks to the core only through the shell's bridge. Dark in both themes, so the theme is not applied.
  document.documentElement.dataset.view = 'recorder'
  startLanguage(useStudio)
  const bridge = recorderBridge()
  if (bridge) root.render(<RecorderBar client={runBrowserRecorder(bridge)} />)
} else {
  // Before the first paint, so the page never flashes the other theme or language.
  watchRanges(document.body)
  keepKeysInDialog()
  keepTyped()
  startTheme(useStudio)
  startLanguage(useStudio)

  root.render(
    <StrictMode>
      <App />
    </StrictMode>,
  )
}
