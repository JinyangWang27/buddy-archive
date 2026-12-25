// Keeps `buddy frames` running and brings what it sends to the screen.

import type { EngineInterface } from 'claude-code'

import { cells } from './cells'
import type { Size } from './mosaic'
import { sessionId } from './session'
import { type Level, Lines, type News, type Picture } from './stream'
import { nameOf } from './text'

const FIRST_PAUSE = 1000
const LONGEST_PAUSE = 60_000
/** A stream that lasted this long was fine, so the next pause is short again. */
const STEADY = 10_000

/** A child that has not sent a picture and the state by then is not a buddy that works. */
const STARTUP = 10_000

/** For this long, once while Claude Code runs, the band says that the program is missing. `/clear` does not start it again. */
const TELLING = 60_000

/** A new level is announced for this long, as in `buddy watch`. */
const MOMENT = 10_000

/** After this many refused repaints in a row, a drawing is probably off screen. */
const PATIENCE = 8

/** The desktop app gets a new picture at most this often, in milliseconds. It replaces the whole one each time. */
const DESKTOP_PAUSE = 250

/** The ID of the side pane. */
export const PANE = 'buddy'

/** The choice of a species that leaves it to the program. */
const HATCHED = 'hatched'

/** The key of the Raster or Image in every drawing. */
export const KEY = 'pet'

/**
 * Whether a terminal shows images can only be learned by drawing one and offering it a new picture: that is
 * refused where the `alt` text stands instead. So an invisible one is drawn beside the mosaic.
 */
export const PROBE = { key: 'probe', source: { rgba: 'AAAAAA==', width: 1, height: 1 } }

/** A place where the pet is drawn. */
export type Site = {
  size: Size
  /** Whether it is drawn as an `Image`, because the terminal has taken one here. */
  isImage: boolean
  /** Refused repaints in a row. */
  pet: { misses: number }
  probe: { misses: number }
}

/** What the desktop app shows. It takes no repaints, so each new picture is a redraw. */
export type Desktop = {
  picture: Picture | null
  /** The picture is younger than `DESKTOP_PAUSE`. */
  isResting: boolean
  /** Whether it was drawn since the last redraw asked for here. If not, nobody looks. */
  isDrawn: boolean
}

/** What there is to draw. */
export type Pet =
  | { link: 'starting' | 'missing' | 'failing' }
  | {
      link: 'live'
      /** `null` before one has hatched, and with a program that does not tell. */
      name: string | null
      width: number
      height: number
      news: News
      notice: string | null
      /** `null` with a program from before it had levels. */
      level: Level | null
    }

/**
 * What the drawings are made from. It lives in the module and not in `$.state`, which `/clear` empties
 * without another `session.start`.
 */
export type Stage = {
  binary: string
  /** One of the species, or `HATCHED`. */
  species: string
  /** The ID of the user's own pet. If empty, `buddy frames` decides, see `species`. */
  ownPet: string
  isFollowing: boolean
  isBandOff: boolean
  /** The stored choice as this session last read or wrote it. */
  wasBandOff: boolean
  isWatchingBand: boolean
  isReadingBand: boolean
  /** How often `/pet-band` was used here, to tell that a look began before the latest choice. */
  bandToggles: number
  /** Choices that are being saved. */
  bandSaves: number
  pet: Pet
  /** The band has said for long enough that the program is missing. */
  isMissingTold: boolean
  /** The latest one, or `null` while no child runs. */
  picture: Picture | null
  /** The level that was reached last, for as long as that is news. */
  risen: Level | null
  /** The program behind the stream, or `null` while there is none. */
  program: string | null
  /** The session whose own finished bottle the stream leaves out. */
  session: string | null
  /** Ends the running child so that another starts at once, or `null` while none runs. */
  restart: (() => void) | null
  /** A bottle is being opened. */
  opening: Promise<string> | null
  /** When the button was last pressed or answered, to tell the second click of a double click. */
  pressed: number | null
  /** The event that was shown last when opening, and when. */
  shown: { id: string; at: number } | null
  /** The drawings in the terminal by requestId. */
  sites: Map<string, Site>
  desktop: Desktop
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
    let isTelling = false
    next: for (;;) {
      let link: 'missing' | 'failing' = 'missing'
      for (const binary of binaries) {
        const start = await $.clock.now()
        stage.session = await sessionId($)
        let end = await listen($, stage, binary, stage.session)
        // A program from before `--from` still shows the pet, with this session's own bottle.
        if (end === 'refused' && stage.session !== null) end = await listen($, stage, binary, null)
        if (end === 'moved') continue next
        if (end !== 'missing') link = 'failing'
        if (end !== 'ended') continue
        // Only a stream that drew counts. Waiting for one that never came says nothing good.
        if ((await $.clock.now()) - start >= STEADY) pause = FIRST_PAUSE
        break
      }
      stage.pet = { link }
      if (link === 'missing' && !isTelling) {
        isTelling = true
        $.clock.sleep(TELLING).then(
          () => {
            stage.isMissingTold = true
            if (stage.pet.link === 'missing') $.ui.invalidate('ui.render')
          },
          () => {},
        )
      }
      $.ui.invalidate('ui.render')
      // Rejects once the module is unloaded, which ends this loop.
      await $.clock.sleep(pause)
      pause = Math.min(pause * 2, LONGEST_PAUSE)
    }
  } catch {
    stage.isFollowing = false
  }
}

/** Starts the stream again if `/clear`, `/resume` or the like has put another session in this one's place. */
export async function followSession($: EngineInterface, stage: Stage): Promise<void> {
  if ((await sessionId($)) !== stage.session) stage.restart?.()
}

type End = 'missing' | 'refused' | 'silent' | 'ended' | 'moved'

/** Runs one child until it ends and says how that went. Leaving the loop kills it. */
async function listen($: EngineInterface, stage: Stage, binary: string, from: string | null): Promise<End> {
  const stream = new Lines()
  /** Only from this child. The one on screen may still be from the child before it. */
  let picture: Picture | null = null
  let news: News | null = null
  let notice: string | null = null
  let level: Level | null = null
  let name: string | null = null
  /** Whether this child has set the pane's title. The one before may have left another name there. */
  let isTitled = false
  let drawn = ''
  let isRunning = false
  let isMoved = false
  let code: number | null = null
  const argv = [binary, 'frames']
  if (stage.species !== HATCHED) argv.push('--species', stage.species)
  // One argument, so that nothing in it can be taken for another option.
  if (stage.ownPet !== '') argv.push(`--pet=${stage.ownPet}`)
  if (from !== null) argv.push(`--from=${from}`)
  const output = $.process.spawn({ argv })
  const kill = () => void output.return(undefined as never).catch(() => {})
  stage.restart = () => {
    isMoved = true
    kill()
  }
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
      if (step.done) {
        code = step.value?.code ?? null
        break
      }
      const { stream: pipe, text } = step.value
      if (pipe !== 'stdout') continue
      let frame: Picture | null = null
      for (const message of stream.push(text)) {
        if (message.type === 'frame') frame = message.picture
        else if (message.type === 'state') news = message.news
        else if (message.type === 'level') {
          level = message.level
          if (message.rose) announce($, stage, level)
        } else if (message.type === 'buddy') name = message.name
        else notice = message.text
      }
      picture = frame ?? picture
      if (picture === null || news === null) continue
      const { width, height } = picture
      stage.picture = picture
      stage.program = binary
      const before = nameOf(stage.pet)
      stage.pet = { link: 'live', name, width, height, news, notice, level }
      if (!isTitled || nameOf(stage.pet) !== before) void retitle($, stage)
      isTitled = true
      const wanted = JSON.stringify(stage.pet)
      if (wanted !== drawn) $.ui.invalidate('ui.render')
      drawn = wanted
      if (frame !== null) {
        paint($, stage, frame)
        moveDesktop($, stage)
      }
    }
  } catch {
    // It could not start, or what it writes is not a stream this version can read.
  }
  startup.abort()
  // Kills the child if it still runs.
  kill()
  stage.restart = null
  // The pet stays on screen until the next child has sent its own.
  if (isMoved) return 'moved'
  stage.picture = null
  stage.program = null
  if (drawn !== '') return 'ended'
  // The exit code of a program that does not know one of the arguments.
  if (code === 2) return 'refused'
  return isRunning ? 'silent' : 'missing'
}

/** Gives the pane the name of the Buddy if it is open. */
export async function retitle($: EngineInterface, stage: Stage): Promise<void> {
  try {
    const pane = (await $.ui.panes()).find(({ id }) => id === PANE)
    const title = nameOf(stage.pet)
    // One that waits for room stays as it is, because asking again could place it.
    if (pane?.isPlaced && pane.title !== title) await $.ui.open({ id: PANE, title })
  } catch {
    // The pane works under its old title too.
  }
}

/** Lets the drawings say for a moment that a level was reached. The new level itself redraws them. */
function announce($: EngineInterface, stage: Stage, level: Level): void {
  stage.risen = level
  $.clock.sleep(MOMENT).then(
    () => {
      // A later one has its own moment.
      if (stage.risen !== level) return
      stage.risen = null
      $.ui.invalidate('ui.render')
    },
    () => {},
  )
}

/** A drawing is on screen this long after it was asked for, at the latest. */
const MOUNTED = 250

/**
 * Repaints once more a moment after a drawing was made. Only a repaint tells whether the terminal shows
 * images, and a pet that does not move would never get one.
 */
export function repaintSoon($: EngineInterface, stage: Stage): void {
  $.clock.sleep(MOUNTED).then(
    () => stage.picture?.isPainted && paint($, stage, stage.picture),
    () => {},
  )
}

/** Repaints the pet wherever it is drawn. */
function paint($: EngineInterface, stage: Stage, picture: Picture): void {
  const { sites } = stage
  for (const [requestId, site] of sites) {
    const isCurrent = () => sites.get(requestId) === site
    if (site.isImage) {
      offer(site.pet, () => $.ui.blit({ requestId, key: KEY, source: imageOf(picture) }), () => {
        // The terminal shows images no longer, or this one is off screen. The mosaic is right for both.
        if (site.pet.misses !== PATIENCE || !isCurrent()) return
        site.isImage = false
        $.ui.invalidate('ui.render')
      })
      continue
    }
    offer(site.pet, () => $.ui.blit({ requestId, key: KEY, cells: cells(picture, site.size) }))
    if (!picture.isPainted) continue
    offer(site.probe, () => $.ui.blit({ requestId, ...PROBE }), () => {
      if (site.probe.misses !== 0 || !isCurrent()) return
      site.isImage = true
      $.ui.invalidate('ui.render')
    })
  }
}

/** The picture for a drawing in the desktop app and its size, or `null` if `sizeOf` finds no room for it. */
export function desktopPicture(
  $: EngineInterface,
  stage: Stage,
  sizeOf: (picture: Picture) => Size | null,
): { picture: Picture; size: Size } | null {
  const { desktop } = stage
  if (!desktop.isResting) takePicture($, stage)
  const { picture } = desktop
  const size = picture && sizeOf(picture)
  if (!picture || !size) return null
  // Only now, so that a drawing without the pet is not redrawn when the pet moves.
  desktop.isDrawn = true
  return { picture, size }
}

/** Redraws the desktop app if there is a new picture and the last one has been there long enough. */
function moveDesktop($: EngineInterface, stage: Stage): void {
  const { desktop } = stage
  if (!desktop.isDrawn || desktop.isResting || !takePicture($, stage)) return
  desktop.isDrawn = false
  $.ui.invalidate('ui.render')
}

/** Moves the desktop app on to the latest picture and says whether that is another one. */
function takePicture($: EngineInterface, stage: Stage): boolean {
  const { desktop, picture } = stage
  if (picture === null || picture.rgba === desktop.picture?.rgba) return false
  desktop.picture = picture
  desktop.isResting = true
  $.clock.sleep(DESKTOP_PAUSE).then(
    () => {
      desktop.isResting = false
      // What came in the meantime was held back.
      moveDesktop($, stage)
    },
    () => (desktop.isResting = false),
  )
  return true
}

export const imageOf = ({ rgba, width, height }: Picture) => ({ rgba, width, height })

/** Sends a repaint and counts how many were refused in a row. */
function offer(target: { misses: number }, blit: () => Promise<{ deny?: string }>, then = () => {}): void {
  // Nothing tells when a drawing leaves the screen or returns, so keep asking, but rarely.
  if (target.misses > PATIENCE && target.misses++ % PATIENCE !== 0) return
  blit()
    .then(
      ({ deny }) => (target.misses = deny === undefined ? 0 : target.misses + 1),
      () => target.misses++,
    )
    .then(then)
}
