// Keeps `buddy frames` running and brings what it sends to the screen.

import type { EngineInterface } from 'claude-code'

import { type Scale, cells } from './cells'
import { Lines, type News, type Picture } from './stream'

const FIRST_PAUSE = 1000
const LONGEST_PAUSE = 60_000
/** A stream that lasted this long was fine, so the next pause is short again. */
const STEADY = 10_000

/** A child that has not sent a picture and the state by then is not a buddy that works. */
const STARTUP = 10_000

/** After this many refused repaints in a row, a drawing is probably off screen. */
const PATIENCE = 8

/** The key of the Raster in every drawing. */
export const KEY = 'pet'

/** What there is to draw. */
export type Pet =
  | { link: 'starting' | 'missing' | 'failing' }
  | { link: 'live'; width: number; height: number; news: News }

/**
 * What the drawings are made from. It lives in the module and not in `$.state`, which `/clear` empties
 * without another `session.start`.
 */
export type Stage = {
  binary: string
  species: string
  isFollowing: boolean
  isBandOff: boolean
  pet: Pet
  /** The latest one, or `null` while no child runs. */
  picture: Picture | null
  /** The Rasters on screen by requestId. Only the terminal draws pixels. */
  sites: Map<string, { scale: Scale; misses: number }>
}

/** Keeps one child running for as long as the module is loaded. */
export async function follow($: EngineInterface, stage: Stage): Promise<void> {
  if (stage.isFollowing) return
  stage.isFollowing = true
  try {
    const home = await $.env.get('HOME')
    const binary = stage.binary.replace(/^~(?=\/)/, home ?? '~')
    const binaries = [binary]
    if (binary === 'buddy' && home) binaries.push(`${home}/.cargo/bin/buddy`)
    let pause = FIRST_PAUSE
    for (;;) {
      let link: 'missing' | 'failing' = 'missing'
      for (const binary of binaries) {
        const start = await $.clock.now()
        const end = await listen($, stage, binary)
        if (end !== 'missing') link = 'failing'
        if (end !== 'ended') continue
        // Only a stream that drew counts. Waiting for one that never came says nothing good.
        if ((await $.clock.now()) - start >= STEADY) pause = FIRST_PAUSE
        break
      }
      stage.pet = { link }
      $.ui.invalidate('ui.render')
      // Rejects once the module is unloaded, which ends this loop.
      await $.clock.sleep(pause)
      pause = Math.min(pause * 2, LONGEST_PAUSE)
    }
  } catch {
    stage.isFollowing = false
  }
}

/** Runs one child until it ends and says how that went. Leaving the loop kills it. */
async function listen($: EngineInterface, stage: Stage, binary: string): Promise<'missing' | 'silent' | 'ended'> {
  const stream = new Lines()
  let news: News | null = null
  let drawn = ''
  let isRunning = false
  const output = $.process.spawn({ argv: [binary, 'frames', '--species', stage.species] })
  const startup = new AbortController()
  const late = $.clock.sleep(STARTUP, { signal: startup.signal }).then(
    () => 'late' as const,
    () => 'over' as const,
  )
  try {
    for (;;) {
      const pull = output.next()
      // Only the start has a time limit. A healthy stream may then stay quiet for as long as it likes.
      const step = drawn === '' ? await Promise.race([pull, late]) : await pull
      if (step === 'late' || step === 'over') {
        // It hangs, or writes something else than a stream. The pull ends when the child is killed below.
        pull.catch(() => {})
        isRunning = true
        break
      }
      // It ran, even if it never wrote anything.
      isRunning = true
      if (step.done) break
      const { stream: pipe, text } = step.value
      if (pipe !== 'stdout') continue
      let frame: Picture | null = null
      for (const message of stream.push(text)) {
        if (message.type === 'frame') frame = message.picture
        else news = message.news
      }
      stage.picture = frame ?? stage.picture
      if (stage.picture === null || news === null) continue
      const { width, height } = stage.picture
      stage.pet = { link: 'live', width, height, news }
      const wanted = JSON.stringify(stage.pet)
      if (wanted !== drawn) $.ui.invalidate('ui.render')
      drawn = wanted
      if (frame !== null) paint($, stage, frame)
    }
  } catch {
    // It could not start, or what it writes is not a stream this version can read.
  }
  startup.abort()
  // Kills the child if it still runs.
  output.return(undefined as never).catch(() => {})
  stage.picture = null
  if (drawn !== '') return 'ended'
  return isRunning ? 'silent' : 'missing'
}

/** Repaints the pet wherever it is drawn. */
function paint($: EngineInterface, stage: Stage, picture: Picture): void {
  for (const [requestId, site] of stage.sites) {
    // Nothing tells when a drawing leaves the screen or returns, so keep asking, but rarely.
    if (site.misses > PATIENCE && site.misses++ % PATIENCE !== 0) continue
    $.ui.blit({ requestId, key: KEY, cells: cells(picture, site.scale) }).then(
      ({ deny }) => (site.misses = deny === undefined ? 0 : site.misses + 1),
      () => site.misses++,
    )
  }
}
