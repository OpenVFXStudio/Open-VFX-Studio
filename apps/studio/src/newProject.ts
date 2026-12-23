// Stand-in until the branch home-functions is joined (its own file of this name wins): a project started by one click
// on a shape, and whether files are held over the window.
import { useStudio } from './store'

export async function startProject(_size: { width: number; height: number }): Promise<boolean> {
  useStudio.getState().setNewProjectOpen(true)
  return false
}

export const useFilesOver = (): boolean => false
