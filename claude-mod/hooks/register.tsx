import type { Register } from 'claude-code'

import { cells, sizeOf } from './cells'
import { KEY, type Stage, follow } from './follow'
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
    isFollowing: false,
    isBandOff: false,
    pet: { link: 'starting' },
    picture: null,
    sites: new Map(),
  }
  const { sites } = stage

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
    if (e.surface === 'terminal') sites.delete(e.requestId)
    const { pet: now, picture } = stage
    if (e.props.hasSurvey || stage.isBandOff || now.link === 'starting') return next(e)

    const { maxRows, bodyColumns, isCollapsed } = e.props
    if (e.surface === 'terminal' && !isCollapsed && now.link === 'live' && picture !== null) {
      const { columns, rows } = sizeOf(now, 1)
      const room = bodyColumns - columns - GAP
      // Fullscreen already keeps half of the rows free. Elsewhere `maxRows` is the whole terminal.
      const isFullscreen = e.viewport?.isFullscreen !== false
      if (rows <= (isFullscreen ? maxRows : maxRows / 2) && room >= MIN_TEXT) {
        const { Box, Raster, Text } = $.ui.resolve(e)
        sites.set(e.requestId, { scale: 1, misses: 0 })
        return (
          <Box flexDirection="row" gap={GAP}>
            <Raster key={KEY} columns={columns} rows={rows} cells={cells(picture, 1)} />
            <Box flexDirection="column" justifyContent="center" width={room}>
              {lines(now, room, rows).map(line => (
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
    if (e.surface === 'terminal') sites.delete(e.requestId)
    const { pet: now, picture } = stage
    if (e.surface !== 'terminal' || now.link !== 'live' || picture === null) {
      const { Text } = $.ui.resolve(e)
      const line = summary(now)
      return <Text {...look(line, 'wrap')}>{line.text}</Text>
    }

    const { Box, Raster, Text } = $.ui.resolve(e)
    const { bodyColumns, scroll } = e.props
    // The pet needs a blank row and at least one line of text below it.
    const scale = ([2, 1] as const).find(scale => {
      const { columns, rows } = sizeOf(now, scale)
      return columns <= bodyColumns && rows + 2 <= scroll.bodyRows
    })
    const size = scale && sizeOf(now, scale)
    if (scale) sites.set(e.requestId, { scale, misses: 0 })
    const room = Math.max(1, scroll.bodyRows - (size ? size.rows + 1 : 0))
    return (
      <Box flexDirection="column" gap={1}>
        {scale && size && (
          <Raster key={KEY} columns={size.columns} rows={size.rows} cells={cells(picture, scale)} />
        )}
        <Box flexDirection="column">
          {lines(now, bodyColumns, room).map(line => (
            <Text {...look(line)}>{line.text}</Text>
          ))}
        </Box>
      </Box>
    )
  })
}

const look = ({ isWaiting }: Line, wrap: 'wrap' | 'truncate-end' = 'truncate-end') => ({
  wrap,
  bold: isWaiting,
  dimColor: !isWaiting,
})
