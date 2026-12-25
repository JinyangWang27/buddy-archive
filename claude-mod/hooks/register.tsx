import type { Elements, EngineInterface, Register, RenderSurface } from 'claude-code'

import { bandSizes, cells, desktopBandSizes, desktopPaneSize, desktopSource, paneSize } from './cells'
import { choice, readChoices, toggleBand, togglePicture, watchChoices } from './choices'
import {
  KEY,
  PANE,
  PROBE,
  type Stage,
  desktopPicture,
  follow,
  followSession,
  imageOf,
  repaintSoon,
  retitle,
} from './follow'
import type { Size } from './mosaic'
import { openNext } from './open'
import type { Level, Picture } from './stream'
import {
  LEAST_PREFIX,
  type Line,
  canOpen,
  levelText,
  lines,
  nameOf,
  prefix,
  shortLevelText,
  summary,
  widthOf,
  xpText,
} from './text'

/** Narrower than this, the text beside the pet is not worth reading. */
const MIN_TEXT = 12
const GAP = 2
/** Columns of the button and the gap after it. */
const BUTTON = '[ Open ] '.length
/** Presses of the button closer together than this are one. */
const DOUBLE_CLICK = 500
/** Milliseconds an opened bottle's text stays, as in `buddy watch`. */
const READING = 8000

export const register: Register = (on, options) => {
  const stage: Stage = {
    binary: String(options.binary),
    species: String(options.species),
    ownPet: String(options.pet ?? '').trim(),
    isFollowing: false,
    band: choice('isBandOff'),
    bandPicture: choice('isBandPictureOff'),
    isWatchingChoices: false,
    pet: { link: 'starting' },
    isMissingTold: false,
    picture: null,
    risen: null,
    program: null,
    session: null,
    restart: null,
    opening: null,
    pressed: null,
    shown: null,
    sites: new Map(),
    desktop: { picture: null, isResting: false, isDrawn: false },
  }
  const { sites } = stage

  /** Remembers a drawing. Where the terminal has taken an image before, it gets one right away. */
  const place = (requestId: string, size: Size, wasImage: boolean | undefined) => {
    const isImage = wasImage ?? [...sites.values()].some(site => site.isImage)
    const site = { size, isImage, pet: { misses: 0 }, probe: { misses: 0 } }
    sites.set(requestId, site)
    return site
  }

  on('session.start', async ($, e, next) => {
    await readChoices($, stage)
    // Without a surface, as under `claude -p`, nobody would see the pet.
    if (e.surface !== null) {
      void follow($, stage)
      watchChoices($, stage)
    }
    // Last, so that a name another mod has taken does not cost the pet.
    await $.command.register({ name: 'pet', description: 'Open your Buddy in a side pane' })
    await $.command.register({ name: 'pet-band', description: 'Show or hide your Buddy above the prompt' })
    await $.command.register({
      name: 'pet-picture',
      description: "Show or hide your Buddy's picture above the prompt in terminals. The line of text stays.",
    })
    await $.command.register({ name: 'pet-open', description: 'Open the most urgent bottle and go to its session' })
    return next(e)
  })

  on('session.attach', ($, e, next) => {
    void follow($, stage)
    watchChoices($, stage)
    return next(e)
  })

  // `/clear`, `/resume` and the like go on under another ID without a new `session.start`.
  on('session.load', async ($, e, next) => {
    const loaded = await next(e)
    void followSession($, stage)
    return loaded
  })

  on('command.run', { command: 'pet' }, async $ => {
    const opened = await $.ui.open({ id: PANE, title: nameOf(stage.pet) })
    return { text: opened.isPlaced ? 'Buddy is in the pane.' : `Buddy's pane is waiting: ${opened.reason}` }
  })

  on('command.run', { command: 'pet-band' }, async $ => ({ text: await toggleBand($, stage) }))

  on('command.run', { command: 'pet-picture' }, async $ => ({ text: await togglePicture($, stage) }))

  on('command.run', { command: 'pet-open' }, async $ => ({
    text: await openNext($, stage),
    // Its words may come from another device, so they are not for the model.
    isTextDisplayOnly: true,
  }))

  on('ui.render', { component: 'AbovePrompt' },  ($, e, next) => {
    const wasImage = sites.get(e.requestId)?.isImage
    if (e.surface === 'terminal') sites.delete(e.requestId)
    const { pet: now, picture } = stage
    if (e.props.hasSurvey || stage.band.isOff || now.link === 'starting') return next(e)
    // The pane goes on saying it.
    if (now.link === 'missing' && stage.isMissingTold) return next(e)

    const { maxRows, bodyColumns, isCollapsed } = e.props
    // Hidden or without room, the pet is not drawn at all, so nothing repaints it or tries images for it.
    const isShown = e.surface === 'terminal' && !stage.bandPicture.isOff
    if (isShown && !isCollapsed && now.link === 'live' && picture !== null) {
      // Fullscreen already keeps half of the rows free. Elsewhere `maxRows` is the whole terminal.
      const isFullscreen = e.viewport?.isFullscreen !== false
      const size = bandSizes(picture).find(
        ({ columns, rows }) =>
          rows <= (isFullscreen ? maxRows : maxRows / 2) && columns + GAP + MIN_TEXT <= bodyColumns,
      )
      if (size) {
        const ui = $.ui.resolve(e)
        const { Box, Text } = ui
        const { isImage } = place(e.requestId, size, wasImage)
        if (picture.isPainted && !isImage) repaintSoon($, stage)
        const room = bodyColumns - size.columns - GAP
        return (
          <Box flexDirection="row">
            {drawing(ui, picture, size, isImage)}
            <Box width={GAP}>{probe(ui, picture, isImage)}</Box>
            <Box flexDirection="column" justifyContent="center" width={room}>
              {lines(now, room, canOpen(now) ? size.rows - 1 : size.rows).map(line => (
                <Text {...look(line)}>{line.text}</Text>
              ))}
              {/* Beside the button, or below the one line there is without bottles. It never takes a line from them. */}
              <Box flexDirection="row" gap={1}>
                {canOpen(now) && <Box flexShrink={0}>{button($, stage, ui)}</Box>}
                {levelPiece(ui, stage, room - (canOpen(now) ? BUTTON : 0))}
              </Box>
            </Box>
          </Box>
        )
      }
    }
    const ui = $.ui.resolve(e)
    const { Box, Text } = ui
    const line = summary(now)
    const buttonWidth = canOpen(now) ? BUTTON : 0
    // The pet never costs the news a character. Only the name and the level give way to it.
    const forPet = bodyColumns - GAP - LEAST_PREFIX - widthOf(line.text) - buttonWidth
    const sizeOf = (picture: Picture) =>
      desktopBandSizes(picture, maxRows).find(({ columns }) => columns <= forPet) ?? null
    const hasPicture = e.surface === 'desktop' && !isCollapsed && hasStill(stage)
    const still = hasPicture ? desktopPicture($, stage, sizeOf) : null
    const room = bodyColumns - (still ? still.size.columns + GAP : 0)
    // The name gives way to the news.
    const words = prefix(now, room - buttonWidth - widthOf(line.text)) + line.text
    const text = <Text {...look(line)}>{words}</Text>
    if (isCollapsed) return text
    const taken = widthOf(`${words} `) + buttonWidth
    const level = levelPiece(ui, stage, room - taken)
    const row =
      !canOpen(now) && !level ? (
        text
      ) : (
        <Box flexDirection="row" gap={1}>
          {text}
          {level}
          {canOpen(now) && <Box flexShrink={0}>{button($, stage, ui)}</Box>}
        </Box>
      )
    if (!still) return row
    return (
      <Box flexDirection="row" alignItems="center" gap={GAP}>
        <Box flexShrink={0}>{desktopImage(ui, still)}</Box>
        {row}
      </Box>
    )
  })

  /** The title last asked for from the pane's own drawing. */
  let askedTitle: string | null = null
  on('ui.render', { component: 'Pane', requestId: PANE },  ($, e) => {
    // A pane that waited for room when the name changed still has its old title. Asked once for each.
    const title = nameOf(stage.pet)
    if (e.props.title !== title && askedTitle !== title) {
      askedTitle = title
      void retitle($, stage)
    }
    const wasImage = sites.get(e.requestId)?.isImage
    if (e.surface === 'terminal') sites.delete(e.requestId)
    const { pet: now, picture } = stage
    if (e.surface !== 'terminal' || now.link !== 'live' || picture === null) {
      const ui = $.ui.resolve(e)
      const { Box, Text, Progress } = ui
      const line = summary(now)
      const level = now.link === 'live' ? now.level : null
      const isNew = isRisen(stage, level)
      const sizeOf = (picture: Picture) => desktopPaneSize(picture, e.props.bodyColumns)
      const still = e.surface === 'desktop' && hasStill(stage) ? desktopPicture($, stage, sizeOf) : null
      return (
        <Box flexDirection="column">
          {still && <Box marginBottom={1}>{desktopImage(ui, still)}</Box>}
          <Text {...look(line, 'wrap')}>{line.text}</Text>
          {level && (
            <Progress
              label={`Level ${level.level}${isNew ? '!' : ''}`}
              value={level.xp - level.start}
              max={level.next - level.start}
              valueText={xpText(level)}
              {...(isNew && { color: NEWS })}
            />
          )}
          {canOpen(now) && button($, stage, ui)}
        </Box>
      )
    }

    const ui = $.ui.resolve(e)
    const { Box, Text } = ui
    const { bodyColumns, scroll } = e.props
    // Below the pet come a blank row, a line of text and the button. Its row is kept free also while
    // there is nothing to open, so that the pet does not change its size when a bottle arrives.
    const size = paneSize(picture, { columns: bodyColumns, rows: scroll.bodyRows - 3 })
    const isImage = size !== undefined && place(e.requestId, size, wasImage).isImage
    if (size !== undefined && picture.isPainted && !isImage) repaintSoon($, stage)
    const room = Math.max(1, scroll.bodyRows - (size ? size.rows + 1 : 0))
    const hasButton = canOpen(now) && room > 1
    const shown = lines(now, bodyColumns, hasButton ? room - 1 : room)
    // Bottles come first, so the level gets the rows they leave.
    const rest = room - shown.length - (hasButton ? 1 : 0)
    return (
      <Box flexDirection="column">
        {size && drawing(ui, picture, size, isImage)}
        {size && <Box height={1}>{probe(ui, picture, isImage)}</Box>}
        <Box flexDirection="column">
          {shown.map(line => (
            <Text {...look(line)}>{line.text}</Text>
          ))}
          {hasButton && button($, stage, ui)}
          {levelRows(ui, stage, bodyColumns, rest)}
        </Box>
      </Box>
    )
  })
}

/** Opens the most urgent bottle, like Enter in `buddy watch`. */
function button($: EngineInterface, stage: Stage, { Button }: Elements[RenderSurface]) {
  const open = async () => {
    // The second click of a double click may come after a quick answer, and means the same bottle.
    const now = await $.clock.now()
    if (stage.pressed !== null && now - stage.pressed < DOUBLE_CLICK) return
    stage.pressed = now
    const text = await openNext($, stage)
    stage.pressed = await $.clock.now()
    await $.ui.toast(text, { timeoutMs: READING })
  }
  return <Button key="open" label="Open" hotkey="o" autoFocus onPress={open} />
}

/** Stands out from everything else the mod writes. */
const NEWS = 'success'

/** Whether this level was reached a moment ago. */
const isRisen = ({ risen }: Stage, level: Level | null) => risen !== null && risen.level === level?.level

const levelLook = (isNew: boolean) =>
  ({ wrap: 'truncate-end', ...(isNew ? { color: NEWS, bold: true } : { dimColor: true }) }) as const

/** The level in one short piece, or nothing if it does not fit or is not known. */
function levelPiece({ Box, Text }: Elements[RenderSurface], stage: Stage, columns: number) {
  const level = stage.pet.link === 'live' ? stage.pet.level : null
  const isNew = isRisen(stage, level)
  const text = level && shortLevelText(level, isNew, columns)
  if (!text) return null
  return (
    <Box flexShrink={0}>
      <Text {...levelLook(isNew)}>{text}</Text>
    </Box>
  )
}

/** The level and the XP, in one row or two. What does not fit into the rows is left out. */
function levelRows({ Box, Text }: Terminal, stage: Stage, columns: number, rows: number) {
  const level = stage.pet.link === 'live' ? stage.pet.level : null
  if (level === null || rows < 1) return null
  const isNew = isRisen(stage, level)
  const [text, xp] = [levelText(level, isNew), xpText(level)]
  const isOneRow = widthOf(text) + GAP + widthOf(xp) <= columns
  return (
    <Box flexDirection={isOneRow ? 'row' : 'column'} gap={isOneRow ? GAP : 0}>
      <Text {...levelLook(isNew)}>{text}</Text>
      {(isOneRow || rows > 1) && <Text {...levelLook(false)}>{xp}</Text>}
    </Box>
  )
}

type Terminal = Elements['terminal']

/** The pet as a picture where the terminal shows them, else in block characters of the same size. */
function drawing({ Image, Raster }: Terminal, picture: Picture, size: Size, isImage: boolean) {
  if (isImage && picture.isPainted) return <Image key={KEY} {...size} source={imageOf(picture)} alt="Buddy" />
  return <Raster key={KEY} {...size} cells={cells(picture, size)} />
}

/** Whether the desktop app shows the pet. One that cannot be read is not replaced by a species there. */
const hasStill = ({ pet }: Stage) => pet.link === 'live' && pet.notice === null

/** The pet in the desktop app. Where that cannot draw it, the text beside it is enough, so `alt` is blank. */
const desktopImage = ({ Image }: Elements[RenderSurface], { picture, size }: { picture: Picture; size: Size }) => (
  <Image key={KEY} {...size} source={desktopSource(picture)} alt=" " />
)

/** An image nobody sees, in an empty place, to find out whether the terminal shows them. */
const probe = ({ Image }: Terminal, picture: Picture, isImage: boolean) =>
  picture.isPainted && !isImage && <Image {...PROBE} columns={1} rows={1} alt=" " />

const look = ({ isWaiting }: Line, wrap: 'wrap' | 'truncate-end' = 'truncate-end') => ({
  wrap,
  bold: isWaiting,
  dimColor: !isWaiting,
})
