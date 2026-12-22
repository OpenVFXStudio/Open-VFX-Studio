// The two textures grade.frag reads beside the picture: the wheels and curves as a table, and a LUT (pro editor, stage
// 4). Both places that draw the grade use them: GradedMedia's own canvas and the effect host's last pass. The shader
// does the rest (its `table` and `lut`).
import type { HostGrade } from './effect-protocol'

/** A LUT's points as the texture grade.frag reads: `size` a side; blue slices eight in a row, red across and green down
 *  in each; the levels' high bytes in the upper half, their low bytes in the lower one (RGBA, alpha 255). */
export type LutPixels = { size: number; width: number; height: number; data: Uint8Array }

/** Most points a side of a LUT (as the core reads them, `Cube::parse`). */
export const LUT_SIZE_MAX = 65

/** `values`: `size³` points of red, green, blue in 16-bit levels, red fastest (a .cube's order). */
export function lutPixels(size: number, values: Uint16Array): LutPixels {
  const width = size * 8
  const half = size * Math.ceil(size / 8)
  const data = new Uint8Array(width * half * 2 * 4).fill(255)
  for (let b = 0, i = 0; b < size; b++)
    for (let g = 0; g < size; g++)
      for (let r = 0; r < size; r++)
        for (let c = 0; c < 3; c++, i++) {
          const at = (((b >> 3) * size + g) * width + (b % 8) * size + r) * 4 + c
          data[at] = values[i]! >> 8
          data[at + width * half * 4] = values[i]! & 255
        }
  return { size, width, height: half * 2, data }
}

export const GRADE_TABLE_UNIFORMS = ['uTableOn', 'uTable', 'uLutSize', 'uLutStrength', 'uLut'] as const

/** Sets the table and the LUT of a frame's grade for a program in use; the picture stays on texture unit 0. */
export type GradeTables = { set(u: HostGrade, lut: LutPixels | undefined): void; dispose(): void }

export function gradeTables(g: WebGLRenderingContext | WebGL2RenderingContext, prog: WebGLProgram): GradeTables {
  const loc = Object.fromEntries(GRADE_TABLE_UNIFORMS.map((n) => [n, g.getUniformLocation(prog, n)])) as Record<(typeof GRADE_TABLE_UNIFORMS)[number], WebGLUniformLocation | null>
  const made: WebGLTexture[] = []
  const texture = (unit: number): WebGLTexture => {
    const t = g.createTexture()!
    made.push(t)
    g.activeTexture(g.TEXTURE0 + unit)
    g.bindTexture(g.TEXTURE_2D, t)
    // Every texel is read as it is: the shader does its own steps between points.
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, g.NEAREST)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, g.NEAREST)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE)
    g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE)
    return t
  }
  const upload = (w: number, h: number, data: Uint8Array) => g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, w, h, 0, g.RGBA, g.UNSIGNED_BYTE, data)
  let table: WebGLTexture | null = null
  let tableNow: Uint8Array | null = null
  let lutTex: WebGLTexture | null = null
  let lutNow: LutPixels | null = null
  return {
    set(u, lut) {
      const t = u.uTable
      g.uniform1f(loc.uTableOn, t ? 1 : 0)
      if (t) {
        table ??= texture(1)
        g.activeTexture(g.TEXTURE0 + 1)
        g.bindTexture(g.TEXTURE_2D, table)
        if (!tableNow || t.some((v, i) => v !== tableNow![i])) {
          const px = new Uint8Array(256 * 4).fill(255)
          for (let i = 0; i < 256; i++) for (let c = 0; c < 3; c++) px[i * 4 + c] = t[c * 256 + i]!
          upload(256, 1, px)
          tableNow = t.slice()
        }
        g.uniform1i(loc.uTable, 1)
      }
      const shown = lut && u.uLut !== undefined && (u.uLutStrength ?? 0) > 0
      g.uniform1f(loc.uLutSize, shown ? lut.size : 0)
      if (shown) {
        lutTex ??= texture(2)
        g.activeTexture(g.TEXTURE0 + 2)
        g.bindTexture(g.TEXTURE_2D, lutTex)
        if (lutNow !== lut) {
          upload(lut.width, lut.height, lut.data)
          lutNow = lut
        }
        g.uniform1i(loc.uLut, 2)
        g.uniform1f(loc.uLutStrength, u.uLutStrength!)
      }
      g.activeTexture(g.TEXTURE0)
    },
    dispose() {
      for (const t of made) g.deleteTexture(t)
    },
  }
}
