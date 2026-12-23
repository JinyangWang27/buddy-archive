import type { Elements, Register } from 'claude-code'

import { bandSizes, cells, paneSize } from './cells'
import { KEY, PROBE, type Stage, follow, imageOf, repaintSoon } from './follow'
import type { Size } from './mosaic'
import type { Picture } from './stream'
import { type Line, lines, summary } from './text'

const PANE = 'buddy'
const BAND_OFF = 'isBandOff'

/** Narrower than this, the text beside the pet is not worth reading. */
const MIN_TEXT = 12
const GAP = 2

export const register: Register = (on, options) => {
  const stage: Stage = {
    binary: String(options.binary),
    species: String(options.species),
    ownPet: String(options.pet ?? '').trim(),
    isFollowing: false,
    isBandOff: false,
    pet: { link: 'starting' },
    picture: null,
    sites: new Map(),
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
    stage.isBandOff = (await $.store.get(BAND_OFF).catch(() => false)) === true
    // Without a surface, as under `claude -p`, nobody would see the pet.
    if (e.surface !== null) void follow($, stage)
    // Last, so that a name another mod has taken does not cost the pet.
    await $.command.register({ name: 'pet', description: 'Open your Buddy in a side pane' })
    await $.command.register({ name: 'pet-band', description: 'Show or hide your Buddy above the prompt' })
    return next(e)
  })

  on('session.attach', ($, e, next) => {
    void follow($, stage)
    return next(e)
  })

  on('command.run', { command: 'pet' }, async $ => {
    const opened = await $.ui.open({ id: PANE, title: 'Buddy' })
    return { text: opened.isPlaced ? 'Buddy is in the pane.' : `Buddy's pane is waiting: ${opened.reason}` }
  })

  on('command.run', { command: 'pet-band' }, async $ => {
    const isOff = (stage.isBandOff = !stage.isBandOff)
    $.ui.invalidate('ui.render')
    const text = isOff ? 'Buddy is hidden above the prompt.' : 'Buddy is shown above the prompt.'
    try {
      await $.store.set(BAND_OFF, isOff)
    } catch {
      return { text: `${text} This could not be saved for other sessions.` }
    }
    return { text }
  })

  on('ui.render', { component: 'AbovePrompt' },  ($, e, next) => {
    const wasImage = sites.get(e.requestId)?.isImage
    if (e.surface === 'terminal') sites.delete(e.requestId)
    const { pet: now, picture } = stage
    if (e.props.hasSurvey || stage.isBandOff || now.link === 'starting') return next(e)

    const { maxRows, bodyColumns, isCollapsed } = e.props
    if (e.surface === 'terminal' && !isCollapsed && now.link === 'live' && picture !== null) {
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
              {lines(now, room, size.rows).map(line => (
                <Text {...look(line)}>{line.text}</Text>
              ))}
            </Box>
          </Box>
        )
      }
    }
    const { Text } = $.ui.resolve(e)
    const line = summary(now)
    return <Text {...look(line)}>Buddy: {line.text}</Text>
  })

  on('ui.render', { component: 'Pane', requestId: PANE },  ($, e) => {
    const wasImage = sites.get(e.requestId)?.isImage
    if (e.surface === 'terminal') sites.delete(e.requestId)
    const { pet: now, picture } = stage
    if (e.surface !== 'terminal' || now.link !== 'live' || picture === null) {
      const { Text } = $.ui.resolve(e)
      const line = summary(now)
      return <Text {...look(line, 'wrap')}>{line.text}</Text>
    }

    const ui = $.ui.resolve(e)
    const { Box, Text } = ui
    const { bodyColumns, scroll } = e.props
    // The pet needs a blank row and at least one line of text below it.
    const size = paneSize(picture, { columns: bodyColumns, rows: scroll.bodyRows - 2 })
    const isImage = size !== undefined && place(e.requestId, size, wasImage).isImage
    if (size !== undefined && picture.isPainted && !isImage) repaintSoon($, stage)
    const room = Math.max(1, scroll.bodyRows - (size ? size.rows + 1 : 0))
    return (
      <Box flexDirection="column">
        {size && drawing(ui, picture, size, isImage)}
        {size && <Box height={1}>{probe(ui, picture, isImage)}</Box>}
        <Box flexDirection="column">
          {lines(now, bodyColumns, room).map(line => (
            <Text {...look(line)}>{line.text}</Text>
          ))}
        </Box>
      </Box>
    )
  })
}

type Terminal = Elements['terminal']

/** The pet as a picture where the terminal shows them, else in block characters of the same size. */
function drawing({ Image, Raster }: Terminal, picture: Picture, size: Size, isImage: boolean) {
  if (isImage && picture.isPainted) return <Image key={KEY} {...size} source={imageOf(picture)} alt="Buddy" />
  return <Raster key={KEY} {...size} cells={cells(picture, size)} />
}

/** An image nobody sees, in an empty place, to find out whether the terminal shows them. */
const probe = ({ Image }: Terminal, picture: Picture, isImage: boolean) =>
  picture.isPainted && !isImage && <Image {...PROBE} columns={1} rows={1} alt=" " />

const look = ({ isWaiting }: Line, wrap: 'wrap' | 'truncate-end' = 'truncate-end') => ({
  wrap,
  bold: isWaiting,
  dimColor: !isWaiting,
})
