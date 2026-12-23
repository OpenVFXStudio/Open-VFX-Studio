import { writeFile } from 'node:fs/promises'
import path from 'node:path'
import type { Client } from '@modelcontextprotocol/sdk/client/index.js'
import { LoggingMessageNotificationSchema } from '@modelcontextprotocol/sdk/types.js'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { addFakeAsset, cleanupTmp, clipOp, createProject, fakeAsset, hasChrome, hasFfmpeg, human, itemsOf, mcpClient, skipUnless, startBinaryCore, tmpDir, until, type BinaryCore } from './harness.js'

const STALE_TEXT = 'The user changed or is holding this item; call get_timeline and try again.'

// The MCP tool surface: the 19 tools of packages/mcp/src/tools.ts, 6 item-edit shortcuts and get_recovery.
const TOOLS = [
  'get_project', 'get_timeline', 'edit_timelines', 'get_frame', 'list_assets', 'import_media', 'move_to_folder', 'edit_folder', 'remove_media', 'relink_media', 'get_pending_edits', 'get_recovery', 'resolve_pending_edit',
  'begin_run', 'end_run', 'undo_run', 'add_clip', 'add_scene', 'write_scene', 'get_scene_example', 'get_guide', 'add_caption', 'set_captions', 'add_marker', 'set_marker', 'delete_marker', 'add_track', 'move_track', 'delete_track', 'apply_ops', 'render', 'export_queue', 'get_job', 'cancel_job', 'export_otio', 'export_captions', 'list_models', 'find_models', 'install_model', 'inspect_model', 'install_hf_model', 'find_addons', 'install_addon', 'list_addons', 'install_scene_package', 'write_model', 'write_family', 'read_model_docs', 'set_model_guide', 'generate', 'find_objects', 'make_mask', 'set_mask', 'subject_on_top', 'replace_background', 'remove_object', 'upscale_clip', 'make_control_map', 'get_recipe', 'make_again', 'list_looks', 'save_look', 'update_look', 'rename_look', 'run_pipeline', 'save_technique', 'list_techniques', 'run_technique', 'update_technique', 'rename_technique', 'get_control_map', 'set_pose', 'run_chain', 'get_status', 'list_projects', 'open_project', 'new_project', 'list_recording_sources', 'start_recording', 'get_recording', 'stop_recording',
  'move_item', 'trim_item', 'split_item', 'save_frame', 'delete_item', 'move_items', 'ripple_delete', 'cut_range', 'close_gap', 'insert_gap', 'duplicate_items', 'detach_audio', 'set_transition', 'remove_transition', 'set_fade', 'set_volume', 'level_audio', 'set_loudness', 'measure_loudness', 'find_pauses', 'mark_beats', 'set_ducking', 'set_sound', 'remove_noise', 'set_master', 'set_transform', 'set_keys', 'set_chroma_key', 'set_shape_masks', 'set_steady', 'track_object', 'reframe', 'set_speed', 'set_grade', 'copy_settings', 'replace_clip', 'match_grade', 'add_lut', 'list_luts', 'read_scopes', 'add_effect', 'set_effect', 'remove_effect', 'write_effect', 'list_effects', 'keep_effect', 'set_track', 'add_blur', 'add_adjustment', 'set_blur',
  'list_styles', 'create_style', 'edit_style', 'save_style_as', 'use_style', 'rename_style', 'export_style', 'import_style', 'get_style_sources',
].sort()

let core: BinaryCore
let client: Client
const logs: string[] = []
let seqId: string
let v1: string

type Out = { isError?: boolean; content: Array<{ type: string; text?: string; data?: string; mimeType?: string }> }
async function call(name: string, args: Record<string, unknown> = {}): Promise<{ r: Out; text: string; json: () => any }> {
  const r = (await client.callTool({ name, arguments: args })) as Out
  const text = r.content.find((c) => c.type === 'text')?.text ?? ''
  return { r, text, json: () => JSON.parse(text) }
}
async function ok(name: string, args: Record<string, unknown> = {}) {
  const x = await call(name, args)
  expect(x.r.isError ?? false, `${name}: ${x.text}`).toBe(false)
  return x
}
const humanItem = async (id: string) => (await core.api('GET', `/api/item/${id}`)).json.item

beforeAll(async () => {
  core = await startBinaryCore()
  ;({ seqId, v1 } = await createProject(core, { width: 640, height: 360 }))
  await addFakeAsset(core)
  client = await mcpClient(core, { name: 'contract-agent' })
  client.setNotificationHandler(LoggingMessageNotificationSchema, (n) => {
    logs.push(String(n.params.data))
  })
})
afterAll(async () => {
  await client?.close().catch(() => undefined)
  await core.stop()
  cleanupTmp()
})

describe('mcp: tool surface', () => {
  it('lists exactly the documented tools, each with a description and an input schema', async () => {
    const { tools } = await client.listTools()
    expect(tools.map((t) => t.name).sort()).toEqual(TOOLS)
    for (const t of tools) {
      expect(t.description, t.name).toBeTruthy()
      expect(t.inputSchema.type, t.name).toBe('object')
    }
    const byName = new Map(tools.map((t) => [t.name, t]))
    expect(byName.get('set_volume')!.inputSchema.required).toEqual(expect.arrayContaining(['item', 'db']))
    expect(Object.keys(byName.get('add_clip')!.inputSchema.properties!)).toEqual(expect.arrayContaining(['asset', 'track', 'startSec', 'inSec', 'outSec', 'sequence']))
    expect(byName.get('get_timeline')!.inputSchema.required ?? []).toEqual([])
    // Clients may run these without asking; nothing that edits says it only reads.
    expect(byName.get('get_timeline')!.annotations?.readOnlyHint).toBe(true)
    expect(byName.get('set_volume')!.annotations?.readOnlyHint).toBeUndefined()
  })

  it('brings a model in: inspect_model, install_hf_model with a version, write_family reach the core', async () => {
    const { tools } = await client.listTools()
    const byName = new Map(tools.map((t) => [t.name, t]))
    expect(Object.keys(byName.get('install_hf_model')!.inputSchema.properties!).sort()).toEqual(['repo', 'version'])
    expect(Object.keys(byName.get('inspect_model')!.inputSchema.properties!)).toEqual(['model', 'repo'])
    expect(byName.get('write_family')!.inputSchema.required).toEqual(['family', 'familyPy', 'recipe', 'example'])
    // Each answers from the core (its own check of the id), not from the schema: nothing goes to Hugging Face.
    for (const [name, args] of [
      ['inspect_model', { repo: 'not a repo' }],
      ['install_hf_model', { repo: 'not a repo', version: 'q4' }],
      ['write_family', { family: { id: 'Not An Id' }, familyPy: 'x', recipe: {}, example: {} }],
    ] as const) {
      const x = await call(name, args)
      expect(x.r.isError, `${name}: ${x.text}`).toBe(true)
      expect(x.text, name).toMatch(/^Invalid: /)
    }
  })

  it('finds, installs and lists add-ons: find_addons and list_addons read, install_addon asks, generate takes addons', async () => {
    const { tools } = await client.listTools()
    const byName = new Map(tools.map((t) => [t.name, t]))
    expect(byName.get('find_addons')!.inputSchema.required).toEqual(['family'])
    expect(Object.keys(byName.get('install_addon')!.inputSchema.properties!).sort()).toEqual(['family', 'file', 'repo', 'verified'])
    expect(Object.keys(byName.get('list_addons')!.inputSchema.properties!)).toEqual(['family'])
    const addons: any = (byName.get('generate')!.inputSchema.properties as any).addons
    expect(addons.items.additionalProperties).toBe(false)
    expect(Object.keys(addons.items.properties).sort()).toEqual(['end', 'id', 'image', 'mode', 'start', 'strength'])
    // They answer from the core: a family it does not have is refused there, not by the schema.
    for (const [name, args] of [
      ['find_addons', { family: 'no-such-family' }],
      ['install_addon', { repo: 'org/name', family: 'no-such-family' }],
      ['list_addons', { family: 'no-such-family' }],
    ] as const) {
      const x = await call(name, args)
      expect(x.r.isError, `${name}: ${x.text}`).toBe(true)
    }
    const all = (await ok('list_addons')).json()
    expect(Array.isArray(all.addons)).toBe(true)
  })

  it('reads the project through get_project, list_assets and get_timeline', async () => {
    const p = (await ok('get_project')).json()
    expect(p.project.mainSequence).toBe(seqId)
    expect((await ok('list_assets')).json().map((a: any) => a.id)).toEqual(['av'])
    const t = (await ok('get_timeline')).json()
    expect(t.id).toBe(seqId)
    expect(t.tracks.map((x: any) => x.kind).sort()).toEqual(['audio', 'caption', 'video'])
  })
})

describe('mcp: R34 stale-edit protection', () => {
  it('get_timeline, a human edit, set_volume is refused as stale, then re-read and it succeeds', async () => {
    const add = await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'm1', 0)] })
    expect(add.status).toBe(200)
    const t = (await ok('get_timeline')).json()
    expect(itemsOf(t).find((i) => i.id === 'm1').version).toBe(1)

    // The human moves the clip after the agent looked.
    expect((await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'moveItem', sequence: seqId, item: 'm1', start: 60 }] })).status).toBe(200)

    const stale = await call('set_volume', { item: 'm1', db: -6 })
    expect(stale.r.isError).toBe(true)
    expect(stale.text).toBe(STALE_TEXT)
    expect((await humanItem('m1')).volumeDb).toBe(0)

    const fresh = (await ok('get_timeline')).json()
    expect(itemsOf(fresh).find((i) => i.id === 'm1').version).toBe(2)
    const done = (await ok('set_volume', { item: 'm1', db: -6 })).json()
    expect(done.touched).toEqual({ m1: 3 })
    expect(await humanItem('m1')).toMatchObject({ volumeDb: -6, version: 3, start: 60 })
    // The agent tracks its own edits: a second edit needs no re-read.
    expect((await ok('move_item', { item: 'm1', startSec: 5 })).json().touched).toEqual({ m1: 4 })
    expect((await humanItem('m1')).start).toBe(150)
  })

  it('refuses an item the human holds locked with the same retry hint', async () => {
    await core.api('POST', '/api/ops', { actor: human, ops: [clipOp(seqId, v1, 'm2', 300)] })
    await ok('get_timeline')
    expect((await core.api('POST', '/api/locks', { item: 'm2', actor: human })).status).toBe(200)
    const r = await call('delete_item', { item: 'm2' })
    expect([r.r.isError, r.text]).toEqual([true, STALE_TEXT])
    await core.api('DELETE', '/api/locks/m2', { actor: human })
    expect((await call('delete_item', { item: 'm2' })).r.isError ?? false).toBe(false)
  })

  it('reports other failures as `<Code>: <message>` tool errors', async () => {
    const r = await call('add_clip', { asset: 'nope', track: v1, startSec: 0 })
    expect([r.r.isError, r.text]).toEqual([true, 'NotFound: asset nope not found'])
    const bad = await call('move_item', { item: 'ghost', startSec: 1 })
    expect(bad.r.isError).toBe(true)
    expect(bad.text).toMatch(/^NotFound: /)
  })
})

describe('mcp: editing tools convert seconds to frames', () => {
  it('add_clip, split_item, trim_item, add_marker, add_caption and apply_ops', async () => {
    const c = (await ok('add_clip', { asset: 'av', track: v1, startSec: 10, inSec: 1, outSec: 5 })).json()
    const [id] = Object.keys(c.touched)
    expect(await humanItem(id!)).toMatchObject({ start: 300, in: 30, out: 150, type: 'clip' })
    const s = (await ok('split_item', { item: id, atSec: 12 })).json()
    expect(Object.keys(s.touched).length).toBe(2)
    await ok('trim_item', { item: id, edge: 'end', toSec: 11 })
    expect((await humanItem(id!)).out).toBe(60)
    await ok('add_marker', { atSec: 2, label: 'beat', kind: 'chapter' })
    const t = (await ok('get_timeline')).json()
    expect(t.markers).toEqual([expect.objectContaining({ at: 60, label: 'beat', kind: 'chapter' })])
    const cap = (await ok('add_caption', { text: 'hello', startSec: 1, durationSec: 2 })).json()
    expect(cap.touched).toBeDefined()
    const caption = itemsOf((await ok('get_timeline')).json()).find((i) => i.type === 'caption')
    expect(caption).toMatchObject({ text: 'hello', start: 30, duration: 60 })
    const raw = (await ok('apply_ops', { ops: [{ op: 'addMarker', sequence: seqId, marker: { at: 5, label: 'raw', kind: 'marker' } }] })).json()
    expect(raw.rev).toEqual(expect.any(Number))
    const internal = await call('apply_ops', { ops: [{ op: 'removeAsset', asset: 'av' }] })
    expect(internal.r.isError).toBe(true)
    expect(internal.text).toMatch(/^Invalid: /)
    // Edits show up for the human with the agent as actor, named after the MCP client.
    const hist = (await core.api('GET', '/api/history?summary=1')).json.entries
    expect(hist.some((e: any) => e.actor.kind === 'agent' && e.actor.name === 'contract-agent')).toBe(true)
  })
})

describe('mcp: tracks and edits of many items', () => {
  it('tags, a locked track, ripple_delete, insert_gap, close_gap, move_items, duplicate_items, detach_audio and the marker tools reach the core', async () => {
    // Tracks of its own, so the other tests' clips stay where they are; far past them in time.
    const talk = fakeAsset('talk', { hasAudio: true })
    expect((await core.api('POST', '/api/ops', { actor: human, ops: [{ op: 'addAsset', asset: talk }] })).status).toBe(200)
    const track = async (kind: string, name: string) => (await ok('add_track', { kind, name })).json()
    const [pic, over, sound] = [await track('video', 'Cut'), await track('video', 'Over'), await track('audio', 'Takes')]
    const at = async () => (await ok('get_timeline')).json()
    const t0 = await at()
    expect(t0.tracks.find((t: any) => t.id === pic.id)).toMatchObject({ tag: pic.tag, name: 'Cut' })
    const add = async (t: string, startSec: number) => {
      const r = (await ok('add_clip', { asset: 'talk', track: t, startSec, outSec: 2 })).json()
      expect(r.track).toMatchObject({ name: 'Cut', tag: pic.tag })
      return r.created[0] as string
    }
    const [a, b, c] = [await add(pic.tag, 1000), await add('cut', 1002), await add(pic.id, 1004)]
    await ok('set_track', { track: over.tag, name: 'Titles', locked: true, ripple: false, color: '#ff8800', group: 'Text' })
    expect((await at()).tracks.find((t: any) => t.id === over.id)).toMatchObject({ name: 'Titles', locked: true, ripple: false, color: '#ff8800', group: 'Text' })
    const locked = await call('add_clip', { asset: 'av', track: over.tag, startSec: 1000, outSec: 1 })
    expect(locked.r.isError).toBe(true)
    expect(locked.text).toMatch(/^Locked: track Titles \(.+\) is locked\. The user locked it/)
    // Its sound on a track of its own, linked; the cut takes both out and what follows closes up.
    const d = (await ok('detach_audio', { items: [b] })).json()
    expect(d.sound).toEqual([expect.objectContaining({ clip: b, startSec: 1002 })])
    const m = (await ok('add_marker', { atSec: 1005, label: 'end', color: '#112233' })).json().created[0]
    const rip = (await ok('ripple_delete', { items: [b] })).json()
    expect(rip).toMatchObject({ deleted: expect.arrayContaining([b, d.sound[0].item]), closedSec: 2, moved: { items: 1, markers: 1 } })
    const t1 = await at()
    expect(itemsOf(t1).find((i) => i.id === c)).toMatchObject({ start: 1002 * 30 })
    expect(t1.markers.find((x: any) => x.id === m)).toMatchObject({ at: 1003 * 30, color: '#112233' })
    expect((await ok('insert_gap', { atSec: 1002, durationSec: 0.5, tracks: ['Cut'] })).json().moved).toEqual({ items: 1, markers: 0, comments: 0 })
    expect((await humanItem(c)).start).toBe(1002.5 * 30)
    // Its own gap closes again, and the two move on together.
    const more = (await ok('move_items', { items: [a, c], bySec: 1 })).json()
    expect(more.items.map((x: any) => [x.item, x.startSec])).toEqual([[a, 1001], [c, 1003.5]])
    expect((await ok('close_gap', { track: 'Cut', atSec: 1003.2 })).json()).toMatchObject({ closedSec: 0.5, moved: { items: 1 } })
    expect((await humanItem(c)).start).toBe(1003 * 30)
    await ok('move_items', { items: [c], bySec: 0.5 })
    await ok('move_items', { items: [a, c], bySec: -1 })
    const dup = (await ok('duplicate_items', { items: [a, c] })).json()
    expect(dup.copies.map((x: any) => [x.from, x.startSec])).toEqual([[a, 1004.5], [c, 1007]])
    expect(dup.created.slice(0, 2)).toEqual(dup.copies.map((x: any) => x.item))
    // A transition on the cut between two that touch, and a fade at the end.
    const [e, f] = [await add(pic.tag, 1100), await add(pic.tag, 1102)]
    const tr = (await ok('set_transition', { items: [e], kind: 'dip', lengthSec: 0.5, settings: { color: '#ffffff' } })).json()
    expect(tr.transitions).toEqual([expect.objectContaining({ item: e, to: f, kind: 'dip', cutSec: 1102 })])
    expect(await humanItem(e)).toMatchObject({ transition: { to: f, kind: 'dip', length: 15, settings: { color: '#ffffff' } } })
    await ok('remove_transition', { items: [e] })
    expect(await humanItem(e)).not.toHaveProperty('transition')
    await ok('set_fade', { items: [f], outSec: 1 })
    expect(await humanItem(f)).toMatchObject({ fadeOut: 30 })
    await ok('set_marker', { marker: m, label: 'the end', color: null })
    expect((await at()).markers.find((x: any) => x.id === m)).toEqual({ id: m, at: 1003 * 30, atSec: 1003, label: 'the end', kind: 'marker' })
    await ok('delete_marker', { marker: m })
    expect((await ok('move_track', { track: 'Takes', position: 1 })).json().track).toEqual({ id: sound.id, tag: 'A1', name: 'Takes' })
    expect((await call('delete_track', { track: 'Cut' })).text).toContain('withItems')
    await ok('delete_track', { track: 'Cut', withItems: true })
    await ok('set_track', { track: 'Titles', locked: false })
    await ok('delete_track', { track: 'Titles' })
    await ok('delete_track', { track: 'Takes', withItems: true })
    expect((await at()).tracks.map((t: any) => t.id)).not.toContain(pic.id)
  })
})

describe('mcp: keys and built-in looks', () => {
  it('set_keys, set_transform, add_effect, set_effect and remove_effect write what the core accepts', async () => {
    const c = (await ok('add_clip', { asset: 'av', track: v1, startSec: 200, inSec: 2, outSec: 6 })).json()
    const [id] = Object.keys(c.touched)
    // 30 fps: the clip starts at frame 6000 and its footage at frame 60; second 201 is footage frame 90.
    await ok('set_keys', { item: id, property: 'transform.scale', keys: [{ atSec: 201, value: 1.4, ease: 'out' }, { atSec: 200, value: 1 }] })
    expect((await humanItem(id!)).transform.scale).toEqual({ keys: [{ f: 60, v: 1 }, { f: 90, v: 1.4, ease: 'out' }] })
    await ok('set_keys', { item: id, property: 'color.exposure', keys: 0.5 })
    await ok('set_keys', { item: id, property: 'volumeDb', keys: [{ atSec: 200, value: 0 }, { atSec: 201, value: -20 }] })
    await ok('set_transform', { item: id, cropLeft: 0.1, flipX: true, blend: 'screen' })
    expect(await humanItem(id!)).toMatchObject({ color: { exposure: 0.5 }, volumeDb: { keys: [{ f: 60, v: 0 }, { f: 90, v: -20 }] }, transform: { cropLeft: 0.1, flipX: true, blend: 'screen' } })
    const twice = await call('set_keys', { item: id, property: 'transform.x', keys: [{ atSec: 200, value: 0 }, { atSec: 200, value: 5 }] })
    expect(twice.r.isError).toBe(true)
    const added = await ok('add_effect', { item: id, effect: 'flash', settings: { atSec: 202, lengthSec: 0.5, color: '#ff0000' } })
    const fx = JSON.parse(added.r.content[added.r.content.length - 1]!.text!).effect as string
    expect((await humanItem(id!)).effects).toEqual([expect.objectContaining({ id: fx, effect: 'flash', on: true, settings: expect.objectContaining({ at: 120, length: 15, color: '#ff0000' }) })])
    await ok('set_effect', { item: id, id: fx, on: false, settings: { strength: 0.5 } })
    expect((await humanItem(id!)).effects[0]).toMatchObject({ id: fx, on: false, settings: { strength: 0.5 } })
    await ok('remove_effect', { item: id, id: fx })
    expect((await humanItem(id!)).effects ?? []).toEqual([])
  })
})

describe('mcp: colour', () => {
  it('set_grade, copy_settings, set_keys on a wheel, add_lut and list_luts write what the core accepts', async () => {
    const add = async (startSec: number) => Object.keys((await ok('add_clip', { asset: 'av', track: v1, startSec, inSec: 0, outSec: 2 })).json().touched)[0]!
    const [a, b] = [await add(600), await add(610)]
    const cube = path.join(await tmpDir('ovs 룩 '), '밝게 A.cube')
    await writeFile(cube, 'LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n')
    expect((await ok('add_lut', { paths: [cube] })).json().luts).toEqual([{ path: 'luts/밝게 A.cube', size: 2 }])
    await ok('set_grade', { item: a, saturation: 0.2, lift: [0.1, 0, -0.1], gain: 0.05, curveB: [[0, 0.1], [1, 1]], lut: 'luts/밝게 A.cube', lutStrength: 0.5 })
    const graded = { saturation: 0.2, liftR: 0.1, liftB: -0.1, gainR: 0.05, gainG: 0.05, gainB: 0.05, curveB: [[0, 0.1], [1, 1]], lut: 'luts/밝게 A.cube', lutStrength: 0.5 }
    expect((await humanItem(a)).color).toEqual(graded)
    await ok('set_grade', { item: b, exposure: 1 })
    const gave = (await ok('copy_settings', { from: a, to: [b], what: ['color'] })).json()
    expect([gave.parts, gave.changed]).toEqual([['color'], [b]])
    expect((await humanItem(b)).color).toEqual(graded)
    // Without `what`: all that the clip has. Its place goes on too now, b's colour is the same again.
    await ok('set_transform', { item: a, x: 40, opacity: 0.5 })
    expect((await ok('copy_settings', { from: a, to: [b] })).json().parts).toEqual(['place', 'opacity', 'color'])
    expect((await humanItem(b)).transform).toMatchObject({ x: 40, opacity: 0.5 })
    expect((await call('copy_settings', { from: a, to: [a] })).r.isError).toBe(true)
    // Another file in b's place: its place, look and length stay.
    const other = (await ok('replace_clip', { item: b, asset: 'av', fromSec: 1 })).json()
    expect([other.changed, other.fromSec]).toEqual([[b], 1])
    expect(await humanItem(b)).toMatchObject({ asset: 'av', in: 30, out: 90, transform: { x: 40 }, color: graded })
    await ok('replace_clip', { item: b, asset: 'av', fromSec: 0 })
    expect((await call('replace_clip', { item: b, asset: 'gone' })).r.isError).toBe(true)
    await ok('set_keys', { item: b, property: 'color.gammaG', keys: [{ atSec: 610, value: 0 }, { atSec: 611, value: 0.2 }] })
    expect((await humanItem(b)).color.gammaG).toEqual({ keys: [{ f: 0, v: 0 }, { f: 30, v: 0.2 }] })
    await ok('set_grade', { item: b, reset: true })
    await ok('set_grade', { item: b, saturation: -1, pick: '#c81e1e', pickEdge: 0.3, pickInvert: true })
    await ok('set_keys', { item: b, property: 'color.pickRange', keys: [{ atSec: 610, value: 0 }, { atSec: 611, value: 0.2 }] })
    expect((await humanItem(b)).color).toEqual({ saturation: -1, pick: '#c81e1e', pickEdge: 0.3, pickInvert: true, pickRange: { keys: [{ f: 0, v: 0 }, { f: 30, v: 0.2 }] } })
    // The core draws it (its own tests look at the picture; this asset has no file), and says so when there is nothing to show.
    expect((await call('get_frame', { atSec: 610.5, picked: b })).text).toContain('av.mp4')
    expect((await call('get_frame', { atSec: 600.5, picked: a })).text).toContain('give it a pick first')
    await ok('set_grade', { item: b, reset: true })
    expect((await humanItem(b)).color).toBeUndefined()
    expect((await call('set_grade', { item: a, lut: '../a.cube' })).r.isError).toBe(true)
    expect((await call('set_grade', { item: a, lift: 3 })).r.isError).toBe(true)
    expect((await call('set_grade', { item: a, curve: [[0.5, 0], [0.4, 1]] })).r.isError).toBe(true)
    expect((await ok('list_luts', {})).json().luts).toHaveLength(1)
  })
})

describe('mcp: effect pages', () => {
  it('list_effects, add_effect of a built-in page, set_effect, set_keys on its setting, write_effect and keep_effect reach the core', async () => {
    const list = (await ok('list_effects')).json()
    expect(list.builtin.map((c: any) => c.use)).toEqual(expect.arrayContaining(['builtin:vignette', 'builtin:glitch']))
    expect((await ok('list_effects', { name: 'builtin:vignette' })).json().source).toMatch(/^<!-- ovs-effect: /)
    const c = (await ok('add_clip', { asset: 'av', track: v1, startSec: 400, inSec: 0, outSec: 2 })).json()
    const [id] = Object.keys(c.touched)
    const added = await ok('add_effect', { item: id, effect: 'builtin:vignette', settings: { amount: 0.6 } })
    const { effect: fx, path } = JSON.parse(added.r.content[added.r.content.length - 1]!.text!)
    expect(path).toBe('effects/vignette.html')
    expect((await humanItem(id!)).effects).toEqual([{ id: fx, effect: path, on: true, settings: { amount: 0.6, softness: 0.5, color: '#000000' } }])
    const bad = await call('set_effect', { item: id, id: fx, settings: { amount: 3 } })
    expect(bad.r.isError).toBe(true)
    expect(bad.text).toContain('0..1')
    // 30 fps: the clip starts at frame 12000 with its footage at 0; second 401 is footage frame 30.
    await ok('set_keys', { item: id, property: `effects.${fx}.amount`, keys: [{ atSec: 400, value: 0 }, { atSec: 401, value: 1 }] })
    expect((await humanItem(id!)).effects[0].settings.amount).toEqual({ keys: [{ f: 0, v: 0 }, { f: 30, v: 1 }] })
    const noHeader = await call('write_effect', { path: 'glow', source: '<!doctype html>' })
    expect(noHeader.r.isError).toBe(true)
    expect(noHeader.text).toContain('<!-- ovs-effect:')
    const source = '<!-- ovs-effect: {"title": "Glow", "about": "A glow.", "settings": []} -->\n<script>ovs.shader({glsl: "void main() { ovs_color = texture(ovs_input, ovs_uv); }"})</script>\n'
    const w = (await ok('write_effect', { path: 'glow', source })).json()
    expect(w.path).toBe('effects/glow.html')
    const kept = (await ok('keep_effect', { path: w.path })).json()
    expect(kept.use).toBe('kept:glow')
    expect((await ok('list_effects')).json().kept.map((k: any) => k.use)).toContain('kept:glow')
    await ok('remove_effect', { item: id, id: fx })
    // A page's setting named like a look's (glitch's speed, 0 to 30) takes the page's range, not the shake's.
    const g = await ok('add_effect', { item: id, effect: 'builtin:glitch', settings: { speed: 0.5 } })
    const gx = JSON.parse(g.r.content[g.r.content.length - 1]!.text!).effect as string
    expect((await humanItem(id!)).effects[0]).toMatchObject({ id: gx, effect: 'effects/glitch.html', settings: { speed: 0.5 } })
    await ok('remove_effect', { item: id, id: gx })
  })
})

describe('mcp: clip speed', () => {
  it('set_speed and set_keys speed write what the core accepts and never push the next clip', async () => {
    // 30 fps. A 2 s clip (frames 0..60 of the footage) with another clip 3 s after its start on the same track.
    const a = (await ok('add_clip', { asset: 'av', track: v1, startSec: 300, inSec: 0, outSec: 2 })).json()
    const [id] = Object.keys(a.touched)
    const b = (await ok('add_clip', { asset: 'av', track: v1, startSec: 303, inSec: 0, outSec: 2 })).json()
    const [next] = Object.keys(b.touched)
    const half = (await ok('set_speed', { item: id, speed: 0.5 })).json()
    expect(half).toMatchObject({ lengthSec: 3.0, shortened: true })
    expect(await humanItem(id!)).toMatchObject({ start: 9000, speed: 0.5, speedFrom: 0, duration: 90, in: 0, out: 45 })
    expect((await humanItem(next!)).start).toBe(9090)
    // The same keys through set_keys.
    const keys = [{ atSec: 300, value: 1 }, { atSec: 301, value: 2 }]
    await ok('set_speed', { item: id, speed: keys })
    const viaSpeed = await humanItem(id!)
    expect(viaSpeed.speed).toEqual({ keys: [{ f: 0, v: 1 }, { f: 30, v: 2 }] })
    await ok('set_speed', { item: id, speed: 1 })
    await ok('set_keys', { item: id, property: 'speed', keys })
    const viaKeys = await humanItem(id!)
    expect({ ...viaKeys, version: 0 }).toEqual({ ...viaSpeed, version: 0 })
    // A sentence for what has no speed or a bad size.
    const bad = await call('set_speed', { item: id, speed: 40 })
    expect(bad.r.isError).toBe(true)
    expect(bad.text).toMatch(/^Invalid: .*0.1 to 16/)
    const crossing = await call('set_speed', { item: id, speed: [{ atSec: 300, value: 1 }, { atSec: 301, value: -1 }] })
    expect(crossing.r.isError).toBe(true)
    await ok('set_speed', { item: id, speed: 1 })
    expect((await humanItem(id!)).speed).toBeUndefined()
  })
})

describe('mcp: runs', () => {
  it('begin_run groups edits, end_run ends it, undo_run reverts them', async () => {
    const before = itemsOf((await ok('get_timeline')).json()).length
    const run = (await ok('begin_run', { description: 'two clips' })).json()
    expect(run).toMatchObject({ id: expect.any(String), description: 'two clips', endedAt: null, actor: { kind: 'agent', name: 'contract-agent' } })
    await ok('add_clip', { asset: 'av', track: v1, startSec: 100, outSec: 1 })
    await ok('add_clip', { asset: 'av', track: v1, startSec: 110, outSec: 1 })
    expect(itemsOf((await ok('get_timeline')).json()).length).toBe(before + 2)
    const ended = (await ok('end_run')).json()
    expect(ended.id).toBe(run.id)
    expect(ended.endedAt).not.toBeNull()
    const none = await call('end_run')
    expect([none.r.isError, none.text]).toEqual([true, 'No run is active; call begin_run first.'])
    const undone = (await ok('undo_run', { runId: run.id })).json()
    expect(undone).toEqual({ undone: 2, conflicts: [] })
    expect(itemsOf((await ok('get_timeline')).json()).length).toBe(before)
    const h = (await core.api('GET', '/api/history')).json
    expect(h.entries.filter((e: any) => e.runId === run.id)).toHaveLength(2)
    expect(h.runs.find((r: any) => r.id === run.id).endedAt).not.toBeNull()
  })

  // Parallel agents (Open-VFX-Studio-dev specs/2026-12-07-parallel-agents-design.md): subagents share the connection,
  // so a second begin_run keeps the first open, and with two open, end_run names the one it ends.
  it('a second begin_run keeps the first open; end_run then takes runId', async () => {
    const a = (await ok('begin_run', { description: 'a' })).json()
    const b = (await ok('begin_run', { description: 'b' })).json()
    const open = async (id: string) => (await core.api('GET', '/api/history?summary=1')).json.runs.find((r: any) => r.id === id).endedAt === null
    expect([await open(a.id), await open(b.id)]).toEqual([true, true])
    expect((await call('end_run')).r.isError).toBe(true)
    await ok('end_run', { runId: a.id })
    expect([await open(a.id), await open(b.id)]).toEqual([false, true])
    await ok('end_run')
    expect(await open(b.id)).toBe(false)
  })
})

describe('mcp: pending edits and notifications', () => {
  it('tells a connected MCP client about new comments (logging message) and returns them with a frame', async () => {
    const created = await core.api('POST', '/api/comments', { sequence: seqId, captureFrame: hasFfmpeg, comment: { at: 0, text: 'brighten this' }, actor: human })
    expect(created.status).toBe(200)
    const id: string = created.json.comment.id
    const send = await core.api('POST', '/api/send-to-agent', { sequence: seqId, mode: 'connected' })
    expect(send.json).toEqual({ via: 'connected', agent: 'contract-agent' })
    await until('the logging notification', () => logs.find((l) => /new edit requests/.test(l)))
    expect(logs.find((l) => /new edit requests/.test(l))).toBe('1 new edit requests in Open VFX Studio — call get_pending_edits.')

    const pending = await ok('get_pending_edits')
    const list = JSON.parse(pending.text)
    expect(list.map((c: any) => c.id)).toEqual([id])
    expect(list[0].status).toBe('sent')
    if (hasFfmpeg) {
      const img = pending.r.content.find((c) => c.type === 'image')!
      expect(img.mimeType).toBe('image/png')
      expect(Buffer.from(img.data!, 'base64').subarray(1, 4).toString()).toBe('PNG')
      expect(pending.r.content.some((c) => c.type === 'text' && c.text === `comment ${id}`)).toBe(true)
    }
    const res = (await ok('resolve_pending_edit', { id, note: 'done' })).json()
    expect(res.comment).toMatchObject({ id, status: 'resolved', resolution: 'done' })
    expect(JSON.parse((await ok('get_pending_edits')).text)).toEqual([])
  })
})

describe('mcp: scenes and frames', () => {
  it.skipIf(skipUnless(hasFfmpeg, hasChrome))('write_scene + add_scene + get_frame returns a PNG image of the scene', async () => {
    const src = `import { useFrame } from '@ovs/scene'
export default function Scene() {
  useFrame()
  return <div style={{ position: 'absolute', left: 0, top: 0, width: 200, height: 200, background: '#f00' }} />
}
`
    const w = (await ok('write_scene', { path: 'box.tsx', source: src })).json()
    expect(w.path).toBe('scenes/box.tsx')
    const bad = await call('write_scene', { path: '../x.tsx', source: 'x' })
    expect(bad.r.isError).toBe(true)
    await ok('add_scene', { src: 'scenes/box.tsx', track: v1, startSec: 500, durationSec: 2 })
    const frame = await ok('get_frame', { atSec: 501 })
    const img = frame.r.content.find((c) => c.type === 'image')!
    expect(img.mimeType).toBe('image/png')
    const png = Buffer.from(img.data!, 'base64')
    expect(png.subarray(1, 4).toString()).toBe('PNG')
    expect(png.readUInt32BE(16)).toBe(640)
  }, 120_000)

  it('import_media rejects a missing file as an error result', async () => {
    const r = await call('import_media', { paths: [path.join(core.home, 'does-not-exist.mp4')] })
    expect(r.r.isError).toBe(true)
    expect(r.text).toMatch(/^Invalid: /)
  })
})
