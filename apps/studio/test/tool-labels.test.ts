// The Agent tab's step rows: OVS's own tools read as what they do ("Reading the timeline"), not "ovs: get_timeline".
// Other tools (the agent's shell commands, its own tools) keep the title the agent gave.
import { describe, expect, it } from 'vitest'
import { en } from '../src/i18n/en'
import { ko } from '../src/i18n/ko'
import { toolTitle } from '../src/panels/ChatPanel'

describe('step titles', () => {
  it('names OVS tools in words, in the current language', () => {
    expect(toolTitle('ovs: get_timeline', en)).toBe('Read the timeline')
    expect(toolTitle('mcp__ovs__add_track', en)).toBe('Add a track')
    expect(toolTitle('ovs: apply_ops', ko)).toBe('편집 적용')
  })

  it('leaves everything else as the agent wrote it', () => {
    expect(toolTitle('WebFetch https://example.com', en)).toBe('WebFetch https://example.com')
    expect(toolTitle('ls -R scenes', en)).toBe('ls -R scenes')
    // Antigravity's step for a file it reads: the name, not the way to it.
    expect(toolTitle('File /C:/Users/me/내 영상/notes.md', en)).toBe('notes.md')
    expect(toolTitle('File /Users/me/notes.md', en)).toBe('notes.md')
    // A file beside its own folder, as a Mac and another drive have it.
    expect(toolTitle('File ../../videos/Coffee Shop/scenes/intro.html', en)).toBe('intro.html')
    expect(toolTitle('File the report', en)).toBe('File the report')
    expect(toolTitle('ovs: some_new_tool', en)).toBe('ovs: some_new_tool')
  })

  it('every OVS tool has words in every language', () => {
    expect(Object.keys(ko.chat.ovsTool).sort()).toEqual(Object.keys(en.chat.ovsTool).sort())
    expect(Object.keys(en.chat.ovsTool)).toContain('add_track')
  })
})

describe('step titles cover the MCP server', () => {
  it('has words for every tool the OVS MCP server offers', async () => {
    const { existsSync, readFileSync } = await import('node:fs')
    const { dirname, join } = await import('node:path')
    // The workspace root is above wherever the tests run from (jsdom's import.meta.url is not a file URL).
    let dir = process.cwd()
    while (!existsSync(join(dir, 'crates/ovs-tools/src/tools.json')) && dirname(dir) !== dir) dir = dirname(dir)
    const tools = JSON.parse(readFileSync(join(dir, 'crates/ovs-tools/src/tools.json'), 'utf8')) as { name: string }[]
    expect(Object.keys(en.chat.ovsTool).sort()).toEqual(tools.map((t) => t.name).sort())
  })
})

describe("Claude Code's own steps", () => {
  it('internal names (title is the bare tool name) read as words; titles the agent wrote stay', () => {
    expect(toolTitle('ToolSearch', en)).toBe('Find tools')
    expect(toolTitle('SubagentHandback', ko)).toBe('결과 전달')
    expect(toolTitle('TodoWrite', en)).toBe('Update the to-do list')
    expect(toolTitle('Read scenes/title.tsx', en)).toBe('Read scenes/title.tsx')
    expect(Object.keys(ko.chat.agentTool).sort()).toEqual(Object.keys(en.chat.agentTool).sort())
  })
})
