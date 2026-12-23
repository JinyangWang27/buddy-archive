import type { Picture } from './stream'

export type Scale = 1 | 2

/** The terminal's own color, see `RasterProps`. */
const DEFAULT = 0x01000000
const [SPACE, UPPER_HALF, LOWER_HALF] = [0x20, 0x2580, 0x2584]

/** Columns and rows a picture takes. A cell holds two pixels, one above the other. */
export const sizeOf = ({ width, height }: { width: number; height: number }, scale: Scale) => ({
  columns: width * scale,
  rows: Math.ceil((height * scale) / 2),
})

/** Packs a picture into the cells of a `Raster`. */
export function cells(picture: Picture, scale: Scale): string {
  const { width, pixels } = picture
  const { columns, rows } = sizeOf(picture, scale)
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
  return btoa(String.fromCharCode(...new Uint8Array(words.buffer)))
}
