import { useEffect } from 'react'
import { connectLive } from './live'
import { useStudio } from './store'
import { Layout } from './panels/Layout'
import { useFileDrop } from './dropFiles'

export function App() {
  useEffect(() => connectLive(useStudio), [])
  // Files dragged in from Explorer or Finder are imported (the timeline also places them where they land).
  useFileDrop()
  return <Layout />
}
