// Draws a painted picture with block characters. Each cell gets the character and the two colors that come
// closest to the pixels under it. Decision 006 says why these characters.
//
// A mod runs far slower than the same code elsewhere, so the inner loop is plain and works on sums.

import type { Picture } from './stream'

export type Size = { columns: number; rows: number }

/** The terminal's own color, see `RasterProps`. */
export const DEFAULT = 0x01000000
export const SPACE = 0x20

/** Samples along each side of a cell. The characters divide it into eighths. */
const SIDE = 8

/** What it costs a sample to be hidden although it is part of the picture, or painted although it is not. */
const HIDDEN = 20_000
const PAINTED = 8_000

/** How far a color moves away from the mean of its surroundings, so that small eyes stay dark. */
const SHARPNESS = 0.4

/** Sums over some samples: how many, how much of them is filled, red, green, blue, and the squares of all three. */
type Sums = [count: number, filled: number, red: number, green: number, blue: number, squares: number]

const PARTS = 6
/** Each cell has the sums of its 16 upper and lower half columns, then those of its 8 rows. */
const [HALVES, LINES] = [2 * SIDE, SIDE]
const BINS = HALVES + LINES

type Glyph = { code: number; front: number[]; back: number[] }

/** A character that covers those of the given bins for which `isFront` holds. */
function glyph(code: number, from: number, count: number, isFront: (i: number) => boolean): Glyph {
  const bins = Array.from({ length: count }, (_, i) => i)
  const pick = (isWanted: (i: number) => boolean) => bins.filter(isWanted).map(i => (from + i) * PARTS)
  return { code, front: pick(isFront), back: pick(i => !isFront(i)) }
}

/** The quarters a character fills: 1 upper left, 2 upper right, 4 lower left, 8 lower right. */
const QUARTERS = [
  [0x2598, 1], [0x259d, 2], [0x2580, 3], [0x2596, 4], [0x258c, 5], [0x259e, 6], [0x259b, 7],
  [0x2597, 8], [0x259a, 9], [0x2590, 10], [0x259c, 11], [0x2584, 12], [0x2599, 13], [0x259f, 14],
] as const

/** All are from the block Unicode calls Block Elements, which nearly every font for terminals has. */
const GLYPHS: Glyph[] = [
  ...QUARTERS.map(([code, quarters]) =>
    glyph(code, 0, HALVES, i => ((quarters >> Math.floor(i / (SIDE / 2))) & 1) === 1),
  ),
  // Lines one eighth wide look like scratches, so they are left out.
  ...[2, 3, 5, 6].map(eighths => glyph(0x2580 + eighths, HALVES, LINES, y => y >= SIDE - eighths)),
  ...[2, 3, 5, 6].map(eighths => glyph(0x2590 - eighths, 0, HALVES, i => i % SIDE < eighths)),
]
const WHOLE = glyph(SPACE, HALVES, LINES, () => true).front

/** `Raster` cells for a picture, as triplets of a character, its color and the color behind it. */
export function mosaic(picture: Picture, { columns, rows }: Size): Uint32Array {
  const words = new Uint32Array(columns * rows * 3)
  const cells = Array.from({ length: columns * rows }, (_, i) => {
    const bins = collect(picture, i % columns, Math.floor(i / columns), { columns, rows })
    return { bins, whole: add(bins, WHOLE) }
  })
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      const i = row * columns + column
      const cell = cells[i]
      if (cell === undefined || cell.whole[1] === 0) {
        words.set([SPACE, DEFAULT, DEFAULT], i * 3)
        continue
      }
      const [code, front, back] = match(cell.bins, cell.whole)
      // The mean of the cell and those around it, the closer ones counting more.
      const around: Sums = [0, 0, 0, 0, 0, 0]
      for (let y = Math.max(0, row - 1); y <= Math.min(rows - 1, row + 1); y++) {
        for (let x = Math.max(0, column - 1); x <= Math.min(columns - 1, column + 1); x++) {
          const weight = (x === column ? 2 : 1) * (y === row ? 2 : 1)
          cells[y * columns + x]?.whole.forEach((value, part) => (around[part] = (around[part] ?? 0) + value * weight))
        }
      }
      words.set([code, front && colorOf(front, around), back && colorOf(back, around)].map(word => word ?? DEFAULT), i * 3)
    }
  }
  return words
}

/** The sums of one cell, bin after bin. */
function collect({ width, height, pixels }: Picture, column: number, row: number, { columns, rows }: Size): Float64Array {
  const bins = new Float64Array(BINS * PARTS)
  for (let y = 0; y < SIDE; y++) {
    const line = Math.floor(((row * SIDE + y + 0.5) * height) / (rows * SIDE)) * width
    const half = y < SIDE / 2 ? 0 : SIDE
    for (let x = 0; x < SIDE; x++) {
      const at = (line + Math.floor(((column * SIDE + x + 0.5) * width) / (columns * SIDE))) * 4
      const a = (half + x) * PARTS
      const b = (HALVES + y) * PARTS
      bins[a]!++
      bins[b]!++
      const filled = pixels[at + 3]! / 255
      if (filled === 0) continue
      const red = pixels[at]!
      const green = pixels[at + 1]!
      const blue = pixels[at + 2]!
      const squares = (red * red + green * green + blue * blue) * filled
      bins[a + 1]! += filled
      bins[a + 2]! += red * filled
      bins[a + 3]! += green * filled
      bins[a + 4]! += blue * filled
      bins[a + 5]! += squares
      bins[b + 1]! += filled
      bins[b + 2]! += red * filled
      bins[b + 3]! += green * filled
      bins[b + 4]! += blue * filled
      bins[b + 5]! += squares
    }
  }
  return bins
}

function add(bins: Float64Array, starts: number[]): Sums {
  const sums: Sums = [0, 0, 0, 0, 0, 0]
  for (const start of starts) {
    for (let part = 0; part < PARTS; part++) sums[part]! += bins[start + part]!
  }
  return sums
}

/** The best character for a cell, with the sums that color it and what is behind it. `null` is the terminal. */
function match(bins: Float64Array, whole: Sums): [code: number, front: Sums | null, back: Sums | null] {
  let best: [number, Sums | null, Sums | null] = [SPACE, null, null]
  let least = whole[1] * HIDDEN
  const consider = (cost: number, code: number, front: Sums | null, back: Sums | null) => {
    if (cost < least) [least, best] = [cost, [code, front, back]]
  }
  consider(costOf(whole), SPACE, null, whole)
  for (const glyph of GLYPHS) {
    const front = add(bins, glyph.front)
    if (front[1] === 0) continue
    const back = add(bins, glyph.back)
    const cost = costOf(front)
    consider(cost + back[1] * HIDDEN, glyph.code, front, null)
    if (back[1] > 0) consider(cost + costOf(back), glyph.code, front, back)
  }
  return best
}

/** How far samples are from their mean, plus what it costs to fill the empty ones. */
const costOf = ([count, filled, red, green, blue, squares]: Sums) =>
  squares - (red * red + green * green + blue * blue) / filled + (count - filled) * PAINTED

/** The mean color of some samples, moved away from that of their surroundings. */
function colorOf(sums: Sums, around: Sums): number {
  let color = 0
  for (const part of [2, 3, 4] as const) {
    const mean = sums[part] / sums[1]
    const sharp = Math.round(mean + SHARPNESS * (mean - around[part] / around[1]))
    color = (color << 8) | Math.min(255, Math.max(0, sharp))
  }
  return color
}
