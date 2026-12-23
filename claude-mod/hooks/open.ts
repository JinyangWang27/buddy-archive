// Runs `buddy open` and puts its answer into words. docs/agent-integration.md has the format.

import type { EngineInterface } from 'claude-code'

import type { Stage } from './follow'
import { summary } from './text'

/** `buddy open` gives up a jump after five seconds. This is for a program that hangs elsewhere. */
const LIMIT = 10_000
/** For this long, the user probably remembers which session was shown last, and wants the next one. */
const RECENT = 60_000

const VERSION = 1
const ID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/

type Answer =
  | { type: 'opened' | 'waiting'; id: string | null; line: string; where: string }
  | { type: 'nothing'; working: number }

/** Opens the most urgent bottle and says in one line what happened. */
export function openNext($: EngineInterface, stage: Stage): Promise<string> {
  // A double click means one bottle, not two.
  stage.opening ??= run($, stage).finally(() => (stage.opening = null))
  return stage.opening
}

async function run($: EngineInterface, stage: Stage): Promise<string> {
  // Only the program that sends the stream. Trying another after a timeout could open a second bottle.
  if (stage.program === null) return `Buddy: ${summary(stage.pet).text}`
  const argv = [stage.program, 'open']
  // The same ID that the hook gets as `session_id`, also after `/clear`.
  const session = await $.session.id()
  if (ID.test(session)) argv.push(`--from=${session}`)
  const now = await $.clock.now()
  if (stage.shown !== null && now - stage.shown.at < RECENT) argv.push(`--after=${stage.shown.id}`)

  let result
  try {
    result = await $.process.run(argv, { timeoutMs: LIMIT })
  } catch {
    return '`buddy open` did not answer.'
  }
  if (result.exitCode === 1) return 'The bottle could not be opened. Run `buddy open` in a terminal to see why.'
  let answer
  try {
    answer = parse(result.stdout)
  } catch {
    return '`buddy open` did not work (is buddy up to date?)'
  }
  if (answer.type === 'nothing') {
    stage.shown = null
    return answer.working > 0 ? `Nothing waiting · ${answer.working} working` : 'Nothing waiting'
  }
  stage.shown = answer.id === null ? null : { id: answer.id, at: now }
  return `${answer.type === 'opened' ? 'Opened' : 'Still waiting'}: ${answer.line}. ${answer.where}`
}

/** Throws on anything that is not an answer of this version. */
export function parse(text: string): Answer {
  const { v, type, working, id, lines, jump, terminal } = JSON.parse(text)
  if (v !== VERSION) throw new Error(`unknown version ${v}`)
  if (type === 'nothing' && Number.isSafeInteger(working)) return { type, working }
  const line = Array.isArray(lines) ? lines[0] : undefined
  if ((type !== 'opened' && type !== 'waiting') || typeof line !== 'string') throw new Error('unknown answer')
  // It may come from another device and goes back as an argument, so only the shape of an ID passes.
  return { type, id: typeof id === 'string' && ID.test(id) ? id : null, line, where: where(jump, terminal) }
}

function where(jump: unknown, terminal: unknown): string {
  switch (jump) {
    case 'done':
      return 'Went to its pane.'
    case 'failed':
      return terminal === 'rex'
        ? 'Rex did not bring its pane to the front. Is Remote Control on in its settings?'
        : 'Its terminal did not bring the pane to the front.'
    case 'here':
      return 'That is this session.'
    case 'elsewhere':
      return 'It runs on another device.'
    default:
      return 'Its pane is not known.'
  }
}
