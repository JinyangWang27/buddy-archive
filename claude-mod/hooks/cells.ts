// Turns pictures into the cells of a `Raster` and decides how large they appear, on the desktop too.

import { DEFAULT, SPACE, type Size, mosaic } from './mosaic'
import type { Picture } from './stream'

const [UPPER_HALF, LOWER_HALF] = [0x2580, 0x2584]

/** Boxes for a painted pet above the prompt, the first that has room. */
const BAND: Size[] = [{ columns: 20, rows: 10 }, { columns: 16, rows: 8 }]
/**
 * The largest box in the pane. Together with the band it stays below 1,024 cells, so there are never more
 * pairs of colors than a terminal gets at once.
 */
const PANE: Size = { columns: 40, rows: 20 }
/** In a smaller box, a painted pet cannot be recognized. */
const LEAST: Size = { columns: 16, rows: 8 }

/**
 * Boxes in the desktop app, for a species and a painted pet alike. The app draws real pixels, so fewer rows do.
 * The band takes the first that leaves its text whole.
 */
const DESKTOP_BAND: Size[] = [{ columns: 24, rows: 6 }, { columns: 16, rows: 4 }]
const DESKTOP_PANE: Size = { columns: 40, rows: 12 }

/** The size of a species at a scale. A cell holds two of its pixels, one above the other. */
const scaled = ({ width, height }: Picture, scale: number): Size => ({
  columns: width * scale,
  rows: Math.ceil((height * scale) / 2),
})

/** The largest size in a box that keeps the shape of a picture. A cell is twice as tall as wide. */
export function fit({ width, height }: { width: number; height: number }, box: Size): Size {
  const scale = Math.min(box.columns / width, (box.rows * 2) / height)
  const count = (length: number) => Math.max(1, Math.round(length * scale))
  return { columns: count(width), rows: count(height / 2) }
}

/** Sizes for the band, the best one first. */
export const bandSizes = (picture: Picture): Size[] =>
  picture.isPainted ? BAND.map(box => fit(picture, box)) : [scaled(picture, 1)]

/** The size in a pane with this much room, or `undefined` if there is too little. */
export function paneSize(picture: Picture, room: Size): Size | undefined {
  if (!picture.isPainted) {
    const sizes = [scaled(picture, 2), scaled(picture, 1)]
    return sizes.find(({ columns, rows }) => columns <= room.columns && rows <= room.rows)
  }
  if (room.columns < LEAST.columns || room.rows < LEAST.rows) return undefined
  const [columns, rows] = [Math.min(room.columns, PANE.columns), Math.min(room.rows, PANE.rows)]
  return fit(picture, { columns, rows })
}

/** Sizes above the prompt of the desktop app, the best one first. */
export const desktopBandSizes = (picture: Picture, maxRows: number): Size[] =>
  DESKTOP_BAND.map(({ columns, rows }) => fit(picture, { columns, rows: Math.max(1, Math.min(rows, maxRows)) }))

/** The size in a pane of the desktop app. The pane scrolls, so only its width counts. */
export const desktopPaneSize = (picture: Picture, columns: number): Size =>
  fit(picture, { ...DESKTOP_PANE, columns: Math.max(1, Math.min(DESKTOP_PANE.columns, columns)) })

/**
 * Pixels along the longer side up to which a picture is enlarged for the desktop app. That app smooths what
 * it enlarges itself, which blurs a species of 20 by 16. A picture stays below 240 KB, of the 2 MB that all
 * images of one drawing may have.
 */
const SHARP = 240

type Source = { rgba: string; width: number; height: number }

/** What the desktop app gets of the pictures that were enlarged and are still in use. */
const enlarged = new WeakMap<Picture, Source>()

/** A picture as the desktop app gets it: each pixel a square, as large as `SHARP` allows. */
export function desktopSource(picture: Picture): Source {
  const { width, height, rgba } = picture
  const factor = Math.floor(SHARP / Math.max(width, height))
  if (factor < 2) return { rgba, width, height }
  const known = enlarged.get(picture)
  if (known) return known
  // Repeating text is fast here, unlike a loop over every new pixel.
  const bytes = atob(rgba)
  let text = ''
  for (let y = 0; y < height; y++) {
    let line = ''
    for (let x = 0; x < width; x++) {
      const at = (y * width + x) * 4
      line += bytes.slice(at, at + 4).repeat(factor)
    }
    text += line.repeat(factor)
  }
  const source = { rgba: btoa(text), width: width * factor, height: height * factor }
  enlarged.set(picture, source)
  return source
}

/** The mosaics of pictures that are still in use. Each takes some work and is shown again and again. */
const known = new WeakMap<Picture, Map<string, string>>()

/** Packs a picture into the cells of a `Raster`. */
export function cells(picture: Picture, size: Size): string {
  if (!picture.isPainted) return pack(blocks(picture, size))
  const sizes = known.get(picture) ?? new Map<string, string>()
  known.set(picture, sizes)
  const key = `${size.columns}x${size.rows}`
  const packed = sizes.get(key) ?? pack(mosaic(picture, size))
  sizes.set(key, packed)
  return packed
}

function pack(words: Uint32Array): string {
  const bytes = new Uint8Array(words.buffer)
  let text = ''
  // A call takes only so many arguments.
  for (let i = 0; i < bytes.length; i += 4096) text += String.fromCharCode(...bytes.subarray(i, i + 4096))
  return btoa(text)
}

/** Draws every pixel as a square, or as several at a larger size. */
function blocks({ width, pixels }: Picture, { columns, rows }: Size): Uint32Array {
  const scale = columns / width
  /** The color of a pixel, or `null` where the terminal shows through. */
  const colorAt = (x: number, y: number): number | null => {
    const i = (Math.floor(y / scale) * width + Math.floor(x / scale)) * 4
    const [red = 0, green = 0, blue = 0, alpha = 0] = pixels.subarray(i, i + 4)
    return alpha === 0 ? null : (red << 16) | (green << 8) | blue
  }
  const words = new Uint32Array(columns * rows * 3)
  for (let row = 0; row < rows; row++) {
    for (let x = 0; x < columns; x++) {
      const top = colorAt(x, row * 2)
      const bottom = colorAt(x, row * 2 + 1)
      // The empty half must be the background. As the foreground it would show the text color.
      let cell = [SPACE, DEFAULT, DEFAULT]
      if (top !== null) cell = [UPPER_HALF, top, bottom ?? DEFAULT]
      else if (bottom !== null) cell = [LOWER_HALF, bottom, DEFAULT]
      words.set(cell, (row * columns + x) * 3)
    }
  }
  return words
}
