// The line under a finished generate job: a result made while another project was open says where it waits.
import { afterEach, describe, expect, it } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import { JobLine } from '../src/panels/GeneratePanel'
import { useStudio, type Job } from '../src/store'

const job = (result: unknown): Job =>
  ({
    id: 'j1', kind: 'generate', label: 'Z-Image Turbo: a cat', state: 'done', progress: 1, etaSec: null, error: null,
    result, gpu: true, createdAt: 1, startedAt: 1, endedAt: 2, log: [],
  }) as unknown as Job

afterEach(() => {
  cleanup()
  useStudio.setState({ lang: 'en' })
})

describe('JobLine', () => {
  it('a result that waits for its own project names it', () => {
    render(<JobLine job={job({ waitingFor: 'C:\\Videos\\Intro', waitingForName: 'Intro', files: ['generated/j1/image.png'] })} />)
    expect(screen.getByText("Made for Intro, which isn't open: it's added to Intro's media when you open it.")).toBeTruthy()
  })

  it('names the folder when the project has no name, in Korean too', () => {
    useStudio.setState({ lang: 'ko' })
    render(<JobLine job={job({ waitingFor: 'C:\\Videos\\내 영상', waitingForName: null, files: [] })} />)
    expect(screen.getByText('내 영상 프로젝트용으로 만들었어요. 그 프로젝트를 열면 미디어에 추가돼요.')).toBeTruthy()
  })

  it('an ordinary result still says it is in Media', () => {
    render(<JobLine job={job({ assets: ['a1'], files: [] })} />)
    expect(screen.getByText('Added to Media.')).toBeTruthy()
  })
})
