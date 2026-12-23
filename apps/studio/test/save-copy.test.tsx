// File > Save a copy (panels/SaveCopyDialog.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beside, freeCopy, SaveCopyDialog } from '../src/panels/SaveCopyDialog'
import { useStudio } from '../src/store'

const film = { dir: 'C:\\Videos\\Film', name: 'Film' }
let posts: Record<string, unknown>[] = []
let answer: () => Response = () => new Response('{}')

beforeEach(() => {
  posts = []
  answer = () => new Response(JSON.stringify({ dir: 'C:\\Videos\\Film copy 2', name: 'Film copy 2' }))
  useStudio.setState({ lang: 'en', dir: null, toast: null, toastAbout: null })
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    if (String(url) === '/api/recent') return new Response(JSON.stringify({ projects: [{ dir: 'c:/videos/film copy' }] }))
    if (init?.method !== 'POST') return new Response('{}')
    posts.push(JSON.parse(String(init.body)))
    return answer()
  })
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const field = (name: string) => screen.getByLabelText(name) as HTMLInputElement

describe('Save a copy', () => {
  it('names a folder beside the project, with characters Windows refuses replaced', () => {
    expect(beside('C:\\Videos\\Film\\', 'A/B: C.')).toBe('C:\\Videos\\A-B- C')
    expect(beside('/home/me/film', 'Film copy')).toBe('/home/me/Film copy')
    expect(freeCopy(film, (n) => `${n} copy`, ['C:/Videos/FILM COPY', 'D:/Film copy 2'])).toBe('Film copy 2')
  })

  it('is one click: a name and a place no other project has; its toast opens it', async () => {
    const close = vi.fn()
    render(<SaveCopyDialog of={film} onClose={close} />)
    await waitFor(() => expect(field('Name').value).toBe('Film copy 2'))
    expect(field('Folder').value).toBe('C:\\Videos\\Film copy 2')
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(close).toHaveBeenCalled())
    expect(posts).toEqual([{ dir: film.dir, to: 'C:\\Videos\\Film copy 2', name: 'Film copy 2', actor: expect.anything() }])
    expect(useStudio.getState()).toMatchObject({ toast: 'Saved Film copy 2.', toastAbout: { open: { dir: 'C:\\Videos\\Film copy 2' } } })
  })

  it('the folder follows the name until one is chosen, and the media go along when asked', async () => {
    render(<SaveCopyDialog of={film} onClose={() => {}} />)
    fireEvent.change(field('Name'), { target: { value: 'Teaser' } })
    expect(field('Folder').value).toBe('C:\\Videos\\Teaser')
    fireEvent.change(field('Folder'), { target: { value: 'E:\\Teaser' } })
    fireEvent.change(field('Name'), { target: { value: 'Trailer' } })
    fireEvent.click(field('Copy media files too'))
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(posts[0]).toMatchObject({ to: 'E:\\Teaser', name: 'Trailer', media: true }))
  })

  it('a folder with something in it: said in the dialog, which stays', async () => {
    answer = () => new Response(JSON.stringify({ error: { code: 'NotEmpty', message: 'x' } }), { status: 409 })
    const close = vi.fn()
    render(<SaveCopyDialog of={film} onClose={close} />)
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    expect((await screen.findByRole('alert')).textContent).toBe('That folder is not empty. Choose a new one.')
    expect(close).not.toHaveBeenCalled()
  })
})
