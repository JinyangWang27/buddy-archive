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

export type Picture = {
  width: number
  height: number
  /** Red, green, blue and alpha of each pixel, row by row from the top. */
  pixels: Uint8Array
}

export type Message = { type: 'frame'; picture: Picture } | { type: 'state'; news: News }

const VERSION = 1
/** A line is about two thousand characters. Far beyond that, it is not Buddy that writes. */
const LONGEST_LINE = 1024 * 1024

/** Turns pieces of output, cut anywhere, into messages. Throws on anything that is not Buddy's stream. */
export class Lines {
  private rest = ''

  push(text: string): Message[] {
    const lines = (this.rest + text).split('\n')
    this.rest = lines.pop() ?? ''
    if (this.rest.length > LONGEST_LINE) throw new Error('endless line')
    return lines.map(parse).filter(message => message !== null)
  }
}

/** `null` is a message of a type this version of the mod does not know. */
function parse(line: string): Message | null {
  const message = JSON.parse(line)
  if (message.v !== VERSION) throw new Error(`unknown version ${message.v}`)
  if (message.type === 'state') {
    const { waiting, working, bottles } = message
    if (!isCount(waiting) || !isCount(working) || !Array.isArray(bottles) || !bottles.every(isBottle)) {
      throw new Error('state of the wrong shape')
    }
    return { type: 'state', news: { waiting, working, bottles } }
  }
  if (message.type !== 'frame') return null
  const { width, height } = message
  if (!isCount(width) || !isCount(height)) throw new Error('frame without a size')
  const pixels = Uint8Array.from(atob(message.pixels), byte => byte.charCodeAt(0))
  if (pixels.length !== width * height * 4) throw new Error('frame of the wrong size')
  return { type: 'frame', picture: { width, height, pixels } }
}

const isCount = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0

function isBottle(value: unknown): value is Bottle {
  if (typeof value !== 'object' || value === null) return false
  const { urgent, at, lines } = value as Record<string, unknown>
  const isText = Array.isArray(lines) && lines.every(line => typeof line === 'string')
  return typeof urgent === 'boolean' && typeof at === 'number' && isText
}
