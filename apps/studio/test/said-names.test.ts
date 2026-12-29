// English the core writes or sends, said in the language shown: track names, kinds of model, settings, sizes.
import { afterEach, describe, expect, it } from 'vitest'
import type { Track } from '@ovs/project'
import { LANGUAGES, MESSAGES } from '../src/i18n/prefs'
import { formatsOf } from '../src/i18n/format'
import { flatten } from '../../../scripts/words.mjs'
import { whyText } from '../src/panels/ModelStore'
import { resultToast } from '../src/looks'
import { useStudio } from '../src/store'
import { trackCalled, trackName } from '../src/timeline/rows'

const track = (name: string, kind: Track['kind'] = 'video'): Track => ({ id: name, name, kind, items: [] }) as unknown as Track
afterEach(() => useStudio.setState({ lang: 'en' }))

describe('the tracks the core makes', () => {
  it('keep their name in the project and are read in the language shown', () => {
    const de = MESSAGES.de
    expect(['Behind subject', 'Subject', 'Background', 'Webcam', 'Mic', 'Screen sound', 'Interview'].map((n) => trackName(track(n), de))).toEqual(['Hinter dem Motiv', 'Motiv', 'Hintergrund', 'Webcam', 'Mikrofon', 'Computerton', 'Interview'])
    expect(['Captions', 'Captions 2', 'Captions late'].map((n) => trackName(track(n, 'caption'), de))).toEqual(['Untertitel', 'Untertitel 2', 'Captions late'])
    // In English they read as they are stored.
    for (const n of ['Behind subject', 'Subject', 'Background', 'Background blur', 'Screen', 'Screen sound', 'Webcam', 'Mic']) expect(trackName(track(n), MESSAGES.en)).toBe(n)
    useStudio.setState({ lang: 'fr' })
    expect(trackCalled([track('V1'), track('Behind subject')], 1)).toBe('V2 Derrière le sujet')
  })

  it.each(LANGUAGES.map((l) => l.id))('%s: the hint names the track as it is shown', (id) => {
    expect(MESSAGES[id].vfx.subjectOnTopHint).toContain(MESSAGES[id].timeline.made.behindSubject)
  })
})

describe('why a model does not run here', () => {
  it('names the kinds of model it knows, and quotes the others', () => {
    const p = { class: 'WanPipeline', makes: 'text-to-video', says: 'image-to-video' }
    expect(whyText('x', 'tagMismatch', p, MESSAGES.en)).toBe('WanPipeline is for “text to video”, but the repository says “image to video”.')
    useStudio.setState({ lang: 'de' })
    expect(whyText('x', 'tagMismatch', p, MESSAGES.de)).toBe('WanPipeline ist für „Text zu Video“, im Repository steht aber: „Bild zu Video“.')
    expect(whyText('x', 'kind', { tag: 'tabular-regression' }, MESSAGES.de)).toContain('„tabular-regression“')
    expect(whyText('x', 'noRam', { needGb: '16.6', mayGb: '16.0', more: 'yes' }, MESSAGES.ko)).toBe('순서를 기다리는 부분에 RAM 16.6\u00a0GB 필요, 모델이 쓸 수 있는 RAM은 16\u00a0GB. 설정에서 ‘대기 중인 모델이 쓰는 RAM’을 ‘많이’로 바꾸면 돼요.')
    expect(whyText('x', 'tooBig', { label: 'Q4', needGb: '6.5', slowGb: '4', haveGb: '3' }, MESSAGES.de)).toContain('6,5\u00a0GB')
  })

  it.each(LANGUAGES.map((l) => l.id))('%s: has a name of its own for every kind', (id) => {
    for (const [k, v] of Object.entries(MESSAGES[id].modelStore.tasks)) expect(v, k).not.toBe(k)
  })
})

it('a setting a model no longer takes is named as in its form', () => {
  const said = resultToast('Neon', { id: 'l', version: 1, droppedDefaults: ['steps', 'cfg_zero'] } as never, MESSAGES.en)
  expect(said).toContain('“Steps”, “cfg_zero”')
})

describe('spaces that must not break a line', () => {
  it.each(LANGUAGES.map((l) => l.id))('%s: a size keeps its unit beside it', (id) => {
    const wrong = Object.entries(flatten(MESSAGES[id]) as Record<string, string>).filter(([, v]) => /[\d}] (?:GB|MB|KB|Go|Mo|Ko)\b/.test(v.replace(/< 1 MB|(?:不到|小于) 1 MB|1 MB (?:未満|미만)/g, '')))
    expect(wrong).toEqual([])
  })

  it('French: before : ; ! ? and » and after « (docs/i18n/fr.md; a later edit loses them easily)', () => {
    const wrong = Object.entries(flatten(MESSAGES.fr) as Record<string, string>).filter(([, v]) => / [:;!?»](?=$|[\s\u00a0])|« /.test(v) || /[\p{L}\d][;!?](?=$|\s)/u.test(v))
    expect(wrong).toEqual([])
    expect(formatsOf('fr').percent(45)).not.toMatch(/ /)
  })
})
