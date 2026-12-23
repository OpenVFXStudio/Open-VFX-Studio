// A new project in one step: a click on a shape, files dropped with no project open, and the New project dialog filled in
// with a free name and folder.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { useFileDrop } from '../src/dropFiles'
import { projectFromFiles, startProject, useFilesOver } from '../src/newProject'
import { NewProjectDialog } from '../src/panels/NewProjectDialog'
import { useStudio } from '../src/store'
import { buildFixture } from './fixtures'

let posts: { url: string; body: any }[] = []
let gets: string[] = []
const creates = () => posts.filter((p) => p.url === '/api/project/create')
let create: () => { status: number; body: unknown }
const open = () => {
  const fx = buildFixture()
  useStudio.setState({ project: fx.project, dir: 'C:/work/Fx', sequences: fx.sequences, currentSequence: fx.seqId })
}

beforeEach(() => {
  posts = []
  gets = []
  create = () => ({ status: 200, body: { dir: 'C:/films/x', refused: [] } })
  vi.stubGlobal('ovsDesktop', { shell: 'electron', pathOf: (f: { name: string }) => `C:/clips/${f.name}` })
  vi.stubGlobal('fetch', async (url: string, init?: { method?: string; body?: string }) => {
    const u = String(url)
    const ok = (v: unknown, status = 200) => new Response(JSON.stringify(v), { status })
    if (init?.method === 'POST') {
      posts.push({ url: u, body: JSON.parse(init.body ?? '{}') })
      if (u === '/api/project/create') {
        const r = create()
        return ok(r.body, r.status)
      }
      return ok({})
    }
    gets.push(u)
    if (u.startsWith('/api/project/suggest')) {
      const name = new URL(u, 'http://x').searchParams.get('name')!
      return ok({ name: name === 'Trip' ? 'Trip 2' : name, dir: `C:\\films\\${name === 'Trip' ? 'Trip 2' : name}`, parent: 'C:\\films' })
    }
    if (u === '/api/project') return ok({ error: { code: 'NoProject', message: 'no project' } }, 400)
    return ok({ jobs: [], styles: [], pin: null })
  })
  useStudio.setState({ lang: 'en', project: null, dir: null, toast: null, styles: null })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  useStudio.setState({ project: null, dir: null, sequences: new Map(), currentSequence: null, toast: null })
})

describe('a click on a shape', () => {
  it('makes the project at once; the core finds its name and folder', async () => {
    expect(await startProject({ width: 1080, height: 1920 })).toBe(true)
    expect(creates()).toEqual([{ url: '/api/project/create', body: { name: 'New video', fps: 30, width: 1080, height: 1920 } }])
    expect(useStudio.getState().toast).toBeNull()
  })

  it('names it in the person’s language, and says why when it cannot be made', async () => {
    useStudio.setState({ lang: 'ko' })
    create = () => ({ status: 500, body: { error: { code: 'Internal', message: 'os error 112' } } })
    expect(await startProject({ width: 1920, height: 1080 })).toBe(false)
    expect(creates()[0]!.body.name).toBe('새 영상')
    expect(useStudio.getState().toast).toBeTruthy()
  })

  it('makes one project however fast it is clicked', async () => {
    const both = await Promise.all([startProject({ width: 1080, height: 1080 }), startProject({ width: 1080, height: 1080 })])
    expect(both).toEqual([true, false])
    expect(creates()).toHaveLength(1)
  })
})

describe('files with no project open', () => {
  it('make one, and those that cannot be used are named', async () => {
    const why = (name: string) => ({ path: `C:\\clips\\${name}`, why: 'unreadable' })
    create = () => ({ status: 200, body: { refused: [why('a.txt'), why('b.pdf'), why('c.doc'), why('d.zip')] } })
    expect(await projectFromFiles(['C:/clips/해변.mp4', 'C:/clips/a.txt'])).toBe(true)
    expect(creates()).toEqual([{ url: '/api/project/create', body: { files: ['C:/clips/해변.mp4', 'C:/clips/a.txt'], actor: { kind: 'human', name: 'user' } } }])
    expect(useStudio.getState().toast).toBe('OVS could not use these: a.txt, b.pdf, and c.doc and 1 more.')
  })

  it('say it plainly when none can be used, and when a folder was dropped', async () => {
    const refuse = (why: string) => () => ({ status: 400, body: { error: { code: 'NoUsableFiles', message: 'No video', refused: [{ path: 'C:/clips/a', why }] } } })
    create = refuse('unreadable')
    expect(await projectFromFiles(['C:/clips/a'])).toBe(false)
    expect(useStudio.getState().toast).toBe('OVS found no video, picture or sound that it can read.')
    create = refuse('folder')
    expect(await projectFromFiles(['C:/clips/a'])).toBe(false)
    expect(useStudio.getState().toast).toBe('Drop the files themselves, not their folder.')
  })

  it('bring their subtitles along; subtitles alone need a project', async () => {
    expect(await projectFromFiles(['C:/clips/a.srt'])).toBe(false)
    expect(posts).toEqual([])
    expect(useStudio.getState().toast).toBe('Open or make a project first, then drop your files in.')
    // How its letters are written is asked about; that keeps no other project waiting.
    void projectFromFiles(['C:/clips/a.srt', 'C:/clips/a.mp4'])
    await waitFor(() => expect(posts.some((p) => p.url === '/api/subtitles/read')).toBe(true))
    expect(creates()[0]!.body.files).toEqual(['C:/clips/a.mp4'])
    expect(await startProject({ width: 1080, height: 1080 })).toBe(true)
  })

  const files = (...names: string[]) => ({ types: ['Files'], files: names.map((name) => ({ name })), getData: () => '', dropEffect: 'none' })
  function Page() {
    useFileDrop()
    return <p>{useFilesOver() ? 'over' : 'away'}</p>
  }

  it('can be dropped anywhere in the window; with a project open they go into it', async () => {
    render(<Page />)
    fireEvent.drop(document.body, { dataTransfer: files('a.mp4') })
    await waitFor(() => expect(creates()).toHaveLength(1))
    posts = []
    open()
    fireEvent.drop(document.body, { dataTransfer: files('b.mp4') })
    await waitFor(() => expect(posts.some((p) => p.url === '/api/import')).toBe(true))
    expect(creates()).toEqual([])
  })

  // jsdom has no DragEvent, and with it no relatedTarget.
  const leave = (to: Element | null) => fireEvent(document.body, new MouseEvent('dragleave', { bubbles: true, relatedTarget: to }))
  it('are seen while they are held over the window, and only files', async () => {
    render(<Page />)
    fireEvent.dragOver(document.body, { dataTransfer: { types: ['text/plain'] } })
    expect(screen.getByText('away')).toBeTruthy()
    fireEvent.dragOver(document.body, { dataTransfer: files('a.mp4') })
    expect(screen.getByText('over')).toBeTruthy()
    // From one part of the page to the next.
    leave(document.body)
    expect(screen.getByText('over')).toBeTruthy()
    leave(null)
    expect(screen.getByText('away')).toBeTruthy()
    fireEvent.dragOver(document.body, { dataTransfer: files('a.mp4') })
    fireEvent.drop(document.body, { dataTransfer: files('a.mp4') })
    expect(screen.getByText('away')).toBeTruthy()
  })
})

describe('the New project dialog', () => {
  const field = (n: string) => within(screen.getByRole('dialog')).getByLabelText(n) as HTMLInputElement
  const made = () => posts.find((p) => p.url === '/api/project/create')?.body
  const press = () => fireEvent.click(screen.getByRole('button', { name: 'Create' }))

  it('is filled in, so Create is one click', async () => {
    render(<NewProjectDialog onClose={() => {}} />)
    await waitFor(() => expect(field('Folder').value).toBe('C:\\films\\New video'))
    expect(field('Name').value).toBe('New video')
    press()
    await waitFor(() => expect(made()).toEqual({ name: 'New video', fps: 30, width: 1920, height: 1080 }))
  })

  it('the folder follows a typed name', async () => {
    render(<NewProjectDialog onClose={() => {}} />)
    fireEvent.change(field('Name'), { target: { value: 'Trip' } })
    await waitFor(() => expect(field('Folder').value).toBe('C:\\films\\Trip 2'))
    expect(field('Name').value).toBe('Trip')
  })

  it('until the person says a folder, which stays', async () => {
    render(<NewProjectDialog onClose={() => {}} />)
    await waitFor(() => expect(field('Folder').value).not.toBe(''))
    fireEvent.change(field('Folder'), { target: { value: 'E:/영상/Promo' } })
    expect(field('Name').value).toBe('Promo')
    const asked = gets.length
    fireEvent.change(field('Name'), { target: { value: 'Other' } })
    await new Promise((r) => setTimeout(r, 250))
    expect(gets.length).toBe(asked)
    press()
    await waitFor(() => expect(made()).toEqual({ dir: 'E:/영상/Promo', name: 'Other', fps: 30, width: 1920, height: 1080 }))
  })
})
