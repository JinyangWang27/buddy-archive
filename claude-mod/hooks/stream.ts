// Reads the stream of `buddy frames`: one JSON object per line. docs/agent-integration.md has the format.

/** An unopened bottle, as `buddy frames` sends it. */
export type Bottle = {
  urgent: boolean
  /** Milliseconds since the Unix epoch. */
  at: number
  /** The text from complete to shortest. */
  lines: string[]
}

/** What the sessions are doing, as `buddy frames` sends it. Bottles come most urgent first. */
export type News = { waiting: number; working: number; bottles: Bottle[] }

/** How far the Buddy has come, as `buddy frames` sends it. */
export type Level = {
  level: number
  xp: number
  /** The total at which this level started. */
  start: number
  /** The total at which the next one starts. */
  next: number
}

export type Picture = {
  width: number
  height: number
  /** Red, green, blue and alpha of each pixel, row by row from the top. */
  pixels: Uint8Array
  /** The same in base64, as `Image` takes them. */
  rgba: string
  /** A detailed picture of the user's own pet. A species is made of a few large pixels instead. */
  isPainted: boolean
}

export type Message =
  | { type: 'frame'; picture: Picture }
  | { type: 'state'; news: News }
  /** `rose` says that this level was reached just now. */
  | { type: 'level'; level: Level; rose: boolean }
  /** What the Buddy is called, or `null` if there is none any more. */
  | { type: 'buddy'; name: string | null }
  /** Something the user should know. */
  | { type: 'notice'; text: string }

const VERSION = 1
/** A picture of a pet takes up to 213 thousand characters. Far beyond that, it is not Buddy that writes. */
const LONGEST_LINE = 1024 * 1024

/** Turns pieces of output, cut anywhere, into messages. Throws on anything that is not Buddy's stream. */
export class Lines {
  private rest = ''
  /** Pictures are sent once and shown by their ID, always as the same object. */
  private pictures = new Map<number, Picture>()

  push(text: string): Message[] {
    const lines = (this.rest + text).split('\n')
    this.rest = lines.pop() ?? ''
    if (this.rest.length > LONGEST_LINE) throw new Error('endless line')
    return lines.map(line => this.parse(line)).filter(message => message !== null)
  }

  /** `null` is a message without news, or of a type this version of the mod does not know. */
  private parse(line: string): Message | null {
    const message = JSON.parse(line)
    if (message.v !== VERSION) throw new Error(`unknown version ${message.v}`)
    switch (message.type) {
      case 'frame':
        return { type: 'frame', picture: picture(message, false) }
      case 'picture':
        if (!isCount(message.id)) throw new Error('picture without an ID')
        this.pictures.set(message.id, picture(message, true))
        return null
      case 'show': {
        const shown = this.pictures.get(message.picture)
        if (shown === undefined) throw new Error('unknown picture')
        return { type: 'frame', picture: shown }
      }
      case 'notice':
        if (typeof message.text !== 'string') throw new Error('notice without text')
        return { type: 'notice', text: message.text }
      case 'buddy':
        if (message.name !== null && typeof message.name !== 'string') throw new Error('Buddy without a name')
        return { type: 'buddy', name: message.name === null ? null : plainName(message.name) }
      case 'state': {
        const { waiting, working, bottles } = message
        if (!isCount(waiting) || !isCount(working) || !Array.isArray(bottles) || !bottles.every(isBottle)) {
          throw new Error('state of the wrong shape')
        }
        return { type: 'state', news: { waiting, working, bottles } }
      }
      case 'level': {
        const { level, xp, level_xp: start, next_level_xp: next, rose } = message
        const areCounts = [level, xp, start, next].every(isCount)
        if (!areCounts || !(start <= xp && xp < next) || typeof rose !== 'boolean') {
          throw new Error('level of the wrong shape')
        }
        return { type: 'level', level: { level, xp, start, next }, rose }
      }
      default:
        return null
    }
  }
}

/** Characters in a name, as in the program. */
const LONGEST_NAME = 32
/** Control characters, halves of characters, line breaks, and what turns the direction of the text around it. */
const UNSAFE = /[\p{Cc}\p{Cs}\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/gu

/** A name that is safe to show, or `null` if nothing is left of it. The program checks it too. */
function plainName(name: string): string | null {
  return [...name.replace(UNSAFE, '')].slice(0, LONGEST_NAME).join('').trim() || null
}

function picture(message: Record<string, unknown>, isPainted: boolean): Picture {
  const { width, height, pixels: rgba } = message
  if (!isCount(width) || !isCount(height) || width * height === 0) throw new Error('picture without a size')
  const pixels = Uint8Array.from(atob(String(rgba)), byte => byte.charCodeAt(0))
  if (pixels.length !== width * height * 4) throw new Error('picture of the wrong size')
  return { width, height, pixels, rgba: String(rgba), isPainted }
}

const isCount = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0

function isBottle(value: unknown): value is Bottle {
  if (typeof value !== 'object' || value === null) return false
  const { urgent, at, lines } = value as Record<string, unknown>
  const isText = Array.isArray(lines) && lines.every(line => typeof line === 'string')
  return typeof urgent === 'boolean' && typeof at === 'number' && isText
}
