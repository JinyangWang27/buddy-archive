import type { On, ProcessSpawnResult } from 'claude-code'
import type { Engine, FoundElement } from 'claude-code/testing'
import { describe, expect, mock, test } from 'claude-code/testing'

import { bandSizes, cells, desktopBandSizes, desktopSource, fit, paneSize } from '../hooks/cells'
import { parse } from '../hooks/open'
import { Lines, type Picture } from '../hooks/stream'
import { ANSWERS, CALM, HATCHED, NO_ANSWER, NO_PET, ODD_ANSWER, OWN_PET, WAITING } from './recorded'

const START = { cwd: '/', surface: 'terminal', isInteractive: true } as const
const SCROLL = { offset: 0, bodyRows: 30 }
const BAND = {
  plugin: 'buddy',
  component: 'AbovePrompt',
  requestId: 'band',
  surface: 'terminal',
  props: { hasSurvey: false, isCollapsed: false, isWorking: false, maxRows: 14, bodyColumns: 100, scroll: SCROLL, view: {} },
} as const
const PANE = {
  plugin: 'buddy',
  component: 'Pane',
  requestId: 'buddy',
  surface: 'terminal',
  props: { title: 'Buddy', isFocused: false, bodyColumns: 60, placement: 'dock', scroll: SCROLL, view: {} },
} as const
const ASK = 'claude · buddy · laptop — waiting for you · 2m ago'
/** Stands for what the engine draws. The band always holds it once, as the test's own row. */
const ENGINE = 'engine'
const DONE = 'claude · site · laptop — finished · 7m ago'

/** While a program runs, the kit takes about half a second for each step. */
const SLOW = { timeoutMs: 60_000 }

/** One started program. The test writes its output and ends it. */
class Child {
  private pieces: (string | ProcessSpawnResult)[] = []
  private wake = () => {}
  isKilled = false

  constructor(readonly argv: readonly string[]) {}

  write(...pieces: string[]) {
    this.pieces.push(...pieces)
    this.wake()
  }

  exit(code: number) {
    this.pieces.push({ code, signal: null })
    this.wake()
  }

  async *output(killed?: AbortSignal) {
    // A real child is killed while it is silent too, which a generator alone would not notice.
    killed?.addEventListener('abort', () => this.exit(-1))
    try {
      for (;;) {
        const piece = this.pieces.shift()
        if (piece === undefined) await new Promise<void>(resolve => (this.wake = resolve))
        else if (typeof piece === 'string') yield { stream: 'stdout' as const, text: piece }
        else return { value: piece }
      }
    } finally {
      this.isKilled = true
    }
  }
}

type Blit = { requestId: string; key: string; cells?: string; rgba?: string }
type World = { installed?: (binary: string) => boolean; stored?: Record<string, unknown> }

/** Stands for the engine beneath the mod and for the programs it can start. */
function engine(on: On, { installed = () => true, stored = {} }: World = {}) {
  const clock = mock.clock(on)
  const saved = { ...stored }
  const disk = { isLocked: false, reads: 0, delay: Promise.resolve() }
  on('store.get', async (_, e) => {
    const value = saved[e.key]
    // The other choice is looked at together with this one.
    if (e.key === 'isBandOff') disk.reads++
    await disk.delay
    return { value }
  })
  on('store.set', (_, e) => {
    if (disk.isLocked) throw new Error('locked')
    saved[e.key] = e.value
    return { value: undefined }
  })
  mock.env(on, { HOME: '/home/me' })
  const [children, blits, tried]: [Child[], Blit[], string[]] = [[], [], []]
  const screen = { deny: undefined as string | undefined, showsImages: false }
  on('command.register', (_, e) => ({ value: { command: e.name } }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.attach', (_, e) => ({ clientId: e.clientId }))
  on('process.spawn', async function* (_, e, next) {
    const [binary = ''] = e.argv
    tried.push(binary)
    if (!installed(binary)) throw new Error('ENOENT')
    const child = new Child(e.argv)
    children.push(child)
    return yield* child.output(next.signal)
  })
  on('ui.blit', (_, e) => {
    const { requestId, key } = e
    if ('cells' in e) blits.push({ requestId, key, cells: e.cells })
    else if ('rgba' in e.source) blits.push({ requestId, key, rgba: e.source.rgba })
    const deny = screen.deny ?? ('source' in e && !screen.showsImages ? 'the Image draws its alt' : undefined)
    return { value: deny === undefined ? {} : { deny } }
  })
  on('ui.render', { component: 'AbovePrompt' }, ($, e) => {
    const { Text } = $.ui.resolve(e)
    return <Text>{ENGINE}</Text>
  })
  const latest = () => {
    const child = children.at(-1)
    if (child === undefined) throw new Error('nothing was started')
    return child
  }
  return { clock, children, blits, tried, screen, saved, disk, latest }
}

type Pixel = number | null

/** Unpacks cells to pixels, `null` where the terminal's own background shows. */
function decode(base64: unknown, columns: number, rows: number): Pixel[][] {
  const words = new Uint32Array(Uint8Array.from(atob(String(base64)), c => c.charCodeAt(0)).buffer)
  expect(words.length).toBe(columns * rows * 3)
  const color = (word: number) => (word === 0x01000000 ? null : word)
  return Array.from({ length: rows * 2 }, (_, y) =>
    Array.from({ length: columns }, (_, x) => {
      const [code = 0, front = 0, back = 0] = words.slice((Math.floor(y / 2) * columns + x) * 3)
      if (code === 0x20) return color(back)
      // An empty upper half over a filled lower one would show the theme's text color.
      expect(color(front)).not.toBeNull()
      return color((code === 0x2580) === (y % 2 === 0) ? front : back)
    }),
  )
}

/** The picture in a recorded line, as `decode` gives it. */
function recorded(line: string | undefined): Pixel[][] {
  const { width, height, pixels } = JSON.parse(String(line))
  const bytes = Uint8Array.from(atob(pixels), c => c.charCodeAt(0))
  return Array.from({ length: height }, (_, y) =>
    Array.from({ length: width }, (_, x) => {
      const [red = 0, green = 0, blue = 0, alpha = 0] = bytes.slice((y * width + x) * 4)
      return alpha === 0 ? null : red * 65536 + green * 256 + blue
    }),
  )
}

type Drawing = { findAll: (query: { type: string }) => Promise<FoundElement[]> }

/** The lines of text the mod drew, except those about the level. */
const textsOf = async (ui: Drawing) =>
  (await ui.findAll({ type: 'Text' })).filter(({ text }) => text !== ENGINE && !isAboutLevel(text))
const isAboutLevel = (text: string) => /^(Lv \d|Level \d|\d+ XP,)/.test(text)
/** What the mod wrote about the level. */
const levelsOf = async (ui: Drawing) =>
  (await ui.findAll({ type: 'Text' })).filter(({ text }) => isAboutLevel(text)).map(({ text }) => text)
const wordsOf = async (ui: Drawing) => (await textsOf(ui)).map(({ text }) => text)

const framesOf = (lines: string[]) => lines.filter(line => line.includes('"frame"'))
const stateLine = (news: object) => `${JSON.stringify({ v: 1, type: 'state', ...news })}\n`
const levelLine = (level: number, xp: number, rose = false) => {
  const start = 50 * level * (level - 1)
  const message = { v: 1, type: 'level', level, xp, level_xp: start, next_level_xp: start + 100 * level, rose }
  return `${JSON.stringify(message)}\n`
}
/** What a program from before there were levels sends. */
const withoutLevel = (lines: string[]) => lines.filter(line => !line.includes('"type":"level"'))
const bottle = (n: number, urgent: boolean) => ({ urgent, at: 0, lines: [`long line of bottle ${n}`, `b${n}`] })

describe('the band', () => {
  test('draws the recorded picture and one line per bottle, waiting ones bold', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING)
    await clock.settle()
    expect(latest().argv).toEqual(['buddy', 'frames'])

    const ui = await $.ui.mount(BAND)
    const raster = await ui.find({ type: 'Raster' })
    expect(raster?.props).toMatchObject({ columns: 20, rows: 8 })
    const picture = recorded(framesOf(WAITING).at(-1))
    expect(decode(raster?.props.cells, 20, 8)).toEqual(picture)
    // The raised arm is right of the body.
    expect(picture.some(row => row.slice(16).some(pixel => pixel !== null))).toBe(true)

    const texts = await textsOf(ui)
    expect(texts.map(({ text, props }) => [text, props.bold, props.dimColor])).toEqual([
      [ASK, true, false],
      [DONE, false, true],
    ])
    await ui.unmount()
  })

  test('is animated by repaints alone, and rests when it is not drawn', SLOW, async ($, on) => {
    const { clock, latest, blits, screen } = engine(on)
    await $.session.start(START)
    const [first = '', level = '', state = '', ...rest] = WAITING
    latest().write(first, level, state)
    await clock.settle()
    expect(blits).toEqual([])

    const ui = await $.ui.mount(BAND)
    const before = (await ui.find({ type: 'Raster' }))?.props.cells
    latest().write(...rest)
    await clock.settle()
    expect(blits.map(blit => blit.requestId)).toEqual(rest.map(() => 'band'))
    expect(decode(blits.at(-1)?.cells, 20, 8)).toEqual(recorded(rest.at(-1)))
    expect((await ui.find({ type: 'Raster' }))?.props.cells).toBe(before)

    // Refused repaints change nothing, but soon become rare.
    screen.deny = 'not mounted'
    blits.length = 0
    for (let i = 0; i < 100; i++) latest().write(first)
    await clock.settle()
    expect(blits.length).toBeGreaterThan(8)
    expect(blits.length).toBeLessThan(30)

    // Back on screen, every frame is painted again.
    screen.deny = undefined
    for (let i = 0; i < 8; i++) latest().write(first)
    await clock.settle()
    blits.length = 0
    for (let i = 0; i < 8; i++) latest().write(first)
    await clock.settle()
    expect(blits).toHaveLength(8)
    await ui.unmount()
  })

  test('falls back to one line without room and yields to a survey', SLOW, async ($, on) => {
    const { clock, latest, blits } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING)
    await clock.settle()
    const viewport = { columns: 100, rows: 14, isFullscreen: false }
    for (const site of [
      { ...BAND, props: { ...BAND.props, maxRows: 7 } },
      { ...BAND, props: { ...BAND.props, bodyColumns: 33 } },
      { ...BAND, props: { ...BAND.props, isCollapsed: true } },
      // Outside fullscreen the band may take the whole terminal, but should not.
      { ...BAND, viewport },
    ]) {
      const ui = await $.ui.mount(site)
      expect(await ui.find({ type: 'Raster' })).toBeUndefined()
      expect((await ui.find({ type: 'Text' }))?.text).toBe('Buddy: 1 waiting for you · 1 finished · 1 working')
      await ui.unmount()
    }
    const smallest = await $.ui.mount({ ...BAND, props: { ...BAND.props, maxRows: 8, bodyColumns: 34 } })
    expect(await smallest.find({ type: 'Raster' })).toBeDefined()
    // The shortest version, cut by the terminal.
    expect(await wordsOf(smallest)).toEqual(['buddy — waiting for you', 'site — finished'])
    await smallest.unmount()

    const survey = await $.ui.mount({ ...BAND, props: { ...BAND.props, hasSurvey: true } })
    expect(await wordsOf(survey)).toEqual([])
    latest().write(...framesOf(WAITING))
    blits.length = 0
    await clock.settle()
    expect(blits).toEqual([])
    await survey.unmount()
  })

  test('follows the state: calm, waiting, too many bottles, calm again', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await wordsOf(ui)).toEqual(['nothing waiting · 2 working'])

    latest().write(...WAITING)
    await clock.settle()
    expect(await wordsOf(ui)).toEqual([ASK, DONE])

    const bottles = Array.from({ length: 11 }, (_, n) => bottle(n, n < 9))
    latest().write(stateLine({ waiting: 9, working: 0, bottles }))
    await clock.settle()
    const all = await textsOf(ui)
    // The button takes the last of the eight rows.
    expect(all).toHaveLength(7)
    expect(all[0]?.text).toBe('long line of bottle 0')
    expect(all.at(-1)).toMatchObject({ text: '+5 more', props: { bold: true } })

    // The bottles were opened, but a session still waits.
    latest().write(stateLine({ waiting: 1, working: 0, bottles: [] }))
    await clock.settle()
    expect(await wordsOf(ui)).toEqual(['1 waiting for you'])
    latest().write(stateLine({ waiting: 0, working: 0, bottles: [] }))
    await clock.settle()
    expect(await wordsOf(ui)).toEqual(['nothing waiting'])
    await ui.unmount()
  })

  test('is toggled by /pet-band', SLOW, async ($, on) => {
    const { clock, latest, saved } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    const toggle = () =>
      $.command.run({
        command: 'pet-band',
        args: '',
        origin: { kind: 'composer' },
        presentation: { isFullscreen: true, columns: 100 },
      })
    expect((await toggle()).text).toBe('Buddy is hidden above the prompt.')
    expect(await wordsOf(ui)).toEqual([])
    expect(saved).toEqual({ isBandOff: true })
    expect((await toggle()).text).toBe('Buddy is shown above the prompt.')
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    await ui.unmount()
  })

  test('follows /pet-band of another session, and is redrawn only then', SLOW, async ($, on) => {
    const { clock, latest, saved } = engine(on)
    let redraws = 0
    on('ui.invalidate', (_, e, next) => {
      redraws++
      return next(e)
    })
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    redraws = 0
    await clock.advance(30_000)
    expect(redraws).toBe(0)
    for (const isBandOff of [true, false]) {
      saved.isBandOff = isBandOff
      await clock.advance(3_000)
      expect((await ui.find({ type: 'Raster' })) === undefined).toBe(isBandOff)
    }
    expect(redraws).toBe(2)
    await ui.unmount()
  })

  test('keeps its own choice when that cannot be saved or was just saved', SLOW, async ($, on) => {
    const { clock, latest, disk } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    const toggle = () =>
      $.command.run({
        command: 'pet-band',
        args: '',
        origin: { kind: 'composer' },
        presentation: { isFullscreen: true, columns: 100 },
      })
    disk.isLocked = true
    expect((await toggle()).text).toMatch(/could not be saved/)
    await clock.advance(3_000)
    expect(await wordsOf(ui)).toEqual([])
    await toggle()
    disk.isLocked = false
    // This look reads the old value and is slow to say so.
    let answer = () => {}
    disk.delay = new Promise(resolve => (answer = resolve))
    const { reads } = disk
    await clock.advance(3_000)
    expect(disk.reads).toBe(reads + 1)
    await toggle()
    answer()
    await clock.settle()
    expect(await wordsOf(ui)).toEqual([])
    await ui.unmount()
  })

  test('looks at the store once at a time, and drops what it read before a newer choice', SLOW, async ($, on) => {
    const { clock, latest, disk, saved } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    const toggle = () =>
      $.command.run({
        command: 'pet-band',
        args: '',
        origin: { kind: 'composer' },
        presentation: { isFullscreen: true, columns: 100 },
      })
    // Another session has hidden the band. The look that reads this is slow to say so.
    saved.isBandOff = true
    let answer = () => {}
    disk.delay = new Promise(resolve => (answer = resolve))
    const { reads } = disk
    await clock.advance(9_000)
    expect(disk.reads).toBe(reads + 1)

    // Meanwhile the user hides the band here and shows it again.
    await toggle()
    expect((await toggle()).text).toBe('Buddy is shown above the prompt.')
    expect(saved.isBandOff).toBe(false)
    answer()
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeDefined()

    // Later looks go on as before.
    saved.isBandOff = true
    await clock.advance(3_000)
    expect(disk.reads).toBe(reads + 2)
    expect(await ui.find({ type: 'Raster' })).toBeUndefined()
    await ui.unmount()
  })

  test('stays hidden in the next session', SLOW, async ($, on) => {
    const { clock, latest } = engine(on, { stored: { isBandOff: true } })
    await $.session.start(START)
    latest().write(...WAITING)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await wordsOf(ui)).toEqual([])
    await ui.unmount()
  })
})

describe('the picture in the band', () => {
  const run = ($: Engine, command: string) =>
    $.command.run({
      command,
      args: '',
      origin: { kind: 'composer' },
      presentation: { isFullscreen: true, columns: 100 },
    })
  const HIDDEN = "Buddy's picture is hidden above the prompt in terminals. /pet-picture shows it again."
  const SHOWN = "Buddy's picture is shown above the prompt in terminals. /pet-picture hides it."
  const pictureIn = async (ui: Drawing) => [
    ...(await ui.findAll({ type: 'Raster' })),
    ...(await ui.findAll({ type: 'Image' })),
  ]
  const wide = (bodyColumns: number) => ({ ...BAND, props: { ...BAND.props, bodyColumns } })

  test('is toggled by /pet-picture, and the band is its one line without it', SLOW, async ($, on) => {
    const { clock, latest, saved } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await pictureIn(ui)).toHaveLength(1)
    expect((await run($, 'pet-picture')).text).toBe(HIDDEN)
    expect(saved).toEqual({ isBandPictureOff: true })
    expect(await pictureIn(ui)).toEqual([])
    expect(await wordsOf(ui)).toEqual(['Buddy: 1 waiting for you · 1 finished · 1 working'])
    expect((await run($, 'pet-picture')).text).toBe(SHOWN)
    expect(await pictureIn(ui)).toHaveLength(1)
    expect(await wordsOf(ui)).toEqual([ASK, DONE])
    expect(saved).toEqual({ isBandPictureOff: false })
    await ui.unmount()
  })

  test('leaves the same line at every width as a band too low for it', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    /** Everything that is drawn, in order. */
    const all = async (columns: number, maxRows: number) => {
      const site = wide(columns)
      const ui = await $.ui.mount({ ...site, props: { ...site.props, maxRows } })
      expect(await pictureIn(ui)).toEqual([])
      const boxes = await ui.findAll({ type: 'Box' })
      const drawn = {
        words: await wordsOf(ui),
        levels: await levelsOf(ui),
        buttons: (await ui.findAll({ type: 'Button' })).length,
        // The kit stacks the band and its own row. The band stacks nothing, so it is one row.
        columns: boxes.filter(({ props }) => props.flexDirection === 'column').length,
      }
      await ui.unmount()
      return drawn
    }
    const widths = [30, 50, 65, 80, 100, 200]
    const low = []
    for (const columns of widths) low.push(await all(columns, 7))
    await run($, 'pet-picture')
    for (const [i, columns] of widths.entries()) {
      const drawn = await all(columns, 14)
      expect(drawn).toEqual(low[i])
      expect(drawn).toMatchObject({ buttons: 1, columns: 1 })
      expect(drawn.words).toHaveLength(1)
      expect(drawn.words[0]).toContain('1 waiting for you')
    }
    expect((await all(100, 14)).levels).toHaveLength(1)
  })

  test('is hidden in other open sessions and in later ones', SLOW, async ($, on) => {
    const { clock, latest, saved } = engine(on, { stored: { isBandPictureOff: true } })
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await pictureIn(ui)).toEqual([])
    for (const isOff of [false, true]) {
      saved.isBandPictureOff = isOff
      await clock.advance(3_000)
      expect((await pictureIn(ui)).length === 0).toBe(isOff)
    }
    await ui.unmount()
  })

  test('keeps the choice made here over an older look and a failed save', SLOW, async ($, on) => {
    const { clock, latest, saved, disk } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    // This look reads that the picture is shown, and is slow to say so.
    let answer = () => {}
    disk.delay = new Promise(resolve => (answer = resolve))
    await clock.advance(3_000)
    await run($, 'pet-picture')
    answer()
    await clock.settle()
    expect(await pictureIn(ui)).toEqual([])
    expect(saved.isBandPictureOff).toBe(true)

    disk.isLocked = true
    expect((await run($, 'pet-picture')).text).toBe(`${SHOWN} This could not be saved for other sessions.`)
    await clock.advance(6_000)
    expect(await pictureIn(ui)).toHaveLength(1)
    await ui.unmount()
  })

  test('is a choice of its own beside /pet-band', SLOW, async ($, on) => {
    const { clock, latest, saved } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    await run($, 'pet-band')
    const whole = ' Buddy as a whole is hidden there now, and /pet-band shows it.'
    expect((await run($, 'pet-picture')).text).toBe(HIDDEN + whole)
    expect(saved).toEqual({ isBandOff: true, isBandPictureOff: true })
    expect(await wordsOf(ui)).toEqual([])
    await run($, 'pet-band')
    expect(await pictureIn(ui)).toEqual([])
    expect(await wordsOf(ui)).toEqual(['Buddy: nothing waiting · 2 working'])
    await run($, 'pet-band')
    expect((await run($, 'pet-picture')).text).toBe(SHOWN + whole)
    await run($, 'pet-band')
    expect(await pictureIn(ui)).toHaveLength(1)
    await ui.unmount()
  })

  test('hidden, changes nothing in the pane and on other surfaces', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    const sites = (['terminal', 'desktop', 'vscode', 'mobile'] as const).flatMap(surface => [
      { ...PANE, surface },
      ...(surface === 'terminal' ? [] : [{ ...BAND, surface }]),
    ])
    const all = async () => {
      const drawn = []
      for (const site of sites) {
        const ui = await $.ui.mount(site)
        const pictures = (await pictureIn(ui)).map(({ type, props }) => [type, props.columns, props.rows])
        drawn.push([site.surface, site.component, pictures, await wordsOf(ui), await levelsOf(ui)])
        await ui.unmount()
      }
      return drawn
    }
    const before = await all()
    expect(before.filter(([, , pictures]) => pictures?.length === 1)).toHaveLength(3)
    await run($, 'pet-picture')
    expect(await all()).toEqual(before)
  })

  test('hidden, costs the band no repaint, probe or image', { ...SLOW, options: { pet: 'block' } }, async ($, on) => {
    const { clock, latest, blits, screen } = engine(on)
    screen.showsImages = true
    let redraws = 0
    on('ui.invalidate', (_, e, next) => {
      redraws++
      return next(e)
    })
    await $.session.start(START)
    latest().write(...OWN_PET)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    // Hidden before the repaint that would try an image.
    await run($, 'pet-picture')
    expect(await pictureIn(ui)).toEqual([])
    blits.length = redraws = 0
    const shows = OWN_PET.filter(line => line.includes('"show"'))
    for (let i = 0; i < 10; i++) latest().write(...shows)
    await clock.advance(10_000)
    expect(blits).toEqual([])
    expect(redraws).toBe(0)
    expect(await pictureIn(ui)).toEqual([])

    // The pane finds out by itself, and only it is repainted.
    const pane = await $.ui.mount(PANE)
    for (let i = 0; i < 3; i++) latest().write(...shows)
    await clock.advance(1_000)
    expect(blits.length).toBeGreaterThan(0)
    expect(new Set(blits.map(({ requestId }) => requestId))).toEqual(new Set(['buddy']))
    expect(await pane.findAll({ type: 'Raster' })).toEqual([])
    expect(await pictureIn(pane)).toHaveLength(1)
    await pane.unmount()
    await ui.unmount()
  })
})

describe('the pane', () => {
  test('opens with /pet', SLOW, async ($, on) => {
    const { clock } = engine(on)
    const opened: string[] = []
    on('ui.open', (_, e) => {
      opened.push(e.id)
      return { value: { isPlaced: true } }
    })
    await $.session.start(START)
    await clock.settle()
    await $.command.run({
      command: 'pet',
      args: '',
      origin: { kind: 'composer' },
      presentation: { isFullscreen: true, columns: 160 },
    })
    expect(opened).toEqual(['buddy'])
  })

  test('draws at double size, then at single size, then only text, as room allows', SLOW, async ($, on) => {
    const { clock, latest, blits } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING)
    await clock.settle()
    const picture = recorded(framesOf(WAITING).at(-1))
    for (const [bodyColumns, bodyRows, scale] of [
      [60, 30, 2],
      [40, 19, 2],
      [39, 30, 1],
      [60, 18, 1],
      [20, 11, 1],
      [19, 30, 0],
      [60, 10, 0],
    ] as const) {
      const props = { ...PANE.props, bodyColumns, scroll: { offset: 0, bodyRows } }
      const ui = await $.ui.mount({ ...PANE, props })
      const raster = await ui.find({ type: 'Raster' })
      const [columns, rows] = [20 * scale, 8 * scale]
      if (scale === 0) expect(raster).toBeUndefined()
      else {
        expect(raster?.props).toMatchObject({ columns, rows })
        const pixels = decode(raster?.props.cells, columns, rows)
        pixels.forEach((row, y) => {
          expect(row).toEqual(row.map((_, x) => picture[Math.floor(y / scale)]?.[Math.floor(x / scale)]))
        })
        blits.length = 0
        latest().write(...framesOf(CALM))
        latest().write(...framesOf(WAITING))
        await clock.settle()
        expect(blits.at(-1)?.cells).toBe(raster?.props.cells)
      }
      // Both bottles where there are two lines above the button, else one line that counts them.
      const room = scale === 0 ? bodyRows : bodyRows - rows - 1
      expect(await textsOf(ui)).toHaveLength(Math.min(2, room - 1))
      expect(await ui.findAll({ type: 'Button' })).toHaveLength(1)
      await ui.unmount()
    }
  })

  test('starts with the same line of text on every other surface, as does the band', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    // A session that a remote app attaches to starts without a surface.
    await $.session.start({ cwd: '/', surface: null, isInteractive: false })
    await clock.settle()
    expect(() => latest()).toThrow('nothing was started')
    await $.session.attach({ surface: 'desktop', clientId: 'desktop:default' })
    await clock.settle()
    latest().write(...WAITING)
    await clock.settle()
    for (const surface of ['desktop', 'vscode', 'mobile'] as const) {
      for (const [site, text] of [
        [BAND, 'Buddy: 1 waiting for you · 1 finished · 1 working'],
        [PANE, '1 waiting for you · 1 finished · 1 working'],
      ] as const) {
        const ui = await $.ui.mount({ ...site, surface })
        expect((await ui.find({ type: 'Text' }))?.text).toBe(text)
        await ui.unmount()
      }
    }
  })
})

describe('the desktop app', () => {
  const DESKTOP_BAND = { ...BAND, surface: 'desktop' } as const
  const DESKTOP_PANE = { ...PANE, surface: 'desktop' } as const
  const LINE = 'Buddy: 1 waiting for you · 1 finished · 1 working'
  type Source = { rgba: string; width: number; height: number }
  const imageIn = async (ui: Drawing) => (await ui.findAll({ type: 'Image' }))[0]
  const sourceIn = async (ui: Drawing) => (await imageIn(ui))?.props.source as Source | undefined
  const bytesIn = (source: Source | undefined) => atob(source?.rgba ?? '').length
  /** What the app gets for a picture in the stream. */
  const sharp = (line: string) => {
    const [message] = new Lines().push(line)
    if (message?.type !== 'frame') throw new Error('no frame')
    return desktopSource(message.picture).rgba
  }
  /** Frames that all differ, of one pixel each. */
  const pixel = (n: number) => btoa(String.fromCharCode(n, 0, 0, 255))
  const frame = (n: number) => `${JSON.stringify({ v: 1, type: 'frame', width: 1, height: 1, pixels: pixel(n) })}\n`
  const shownPixel = (n: number) => sharp(frame(n))
  const calm = stateLine({ waiting: 0, working: 0, bottles: [] })
  /** Counts the redraws the mod asks for. */
  const counted = (on: On) => {
    const count = { redraws: 0 }
    on('ui.invalidate', (_, e, next) => {
      count.redraws++
      return next(e)
    })
    return count
  }

  test('shows a species beside the line and above the text of the pane', SLOW, async ($, on) => {
    const { clock, latest, blits } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(...CALM)
    await clock.settle()
    const calmBand = await $.ui.mount(DESKTOP_BAND)
    const resting = await sourceIn(calmBand)
    expect(resting?.rgba).toBe(sharp(String(framesOf(CALM).at(-1))))
    await calmBand.unmount()

    latest().write(...WAITING)
    await clock.settle()
    await clock.advance(250)
    for (const [site, size, text] of [
      [DESKTOP_BAND, { columns: 15, rows: 6 }, LINE],
      [DESKTOP_PANE, { columns: 30, rows: 12 }, LINE.replace('Buddy: ', '')],
    ] as const) {
      const ui = await $.ui.mount(site)
      expect(await ui.findAll({ type: 'Image' })).toHaveLength(1)
      expect((await imageIn(ui))?.props).toMatchObject({ ...size, key: 'pet', alt: ' ' })
      const source = await sourceIn(ui)
      expect(source).toMatchObject({ width: 240, height: 192 })
      expect(bytesIn(source)).toBe(240 * 192 * 4)
      // The raised arm.
      expect(source?.rgba).toBe(sharp(String(framesOf(WAITING).at(-1))))
      expect(source?.rgba).not.toBe(resting?.rgba)
      expect(await wordsOf(ui)).toEqual([text])
      expect(await ui.findAll({ type: 'Button' })).toHaveLength(1)
      await ui.unmount()
    }
    // Repaints are for the terminal.
    expect(blits).toEqual([])
  })

  test('shows a pet of the user\'s own', { ...SLOW, options: { pet: 'block' } }, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(...OWN_PET)
    await clock.settle()
    for (const [site, size] of [
      [DESKTOP_BAND, { columns: 10, rows: 6 }],
      [DESKTOP_PANE, { columns: 19, rows: 12 }],
    ] as const) {
      const ui = await $.ui.mount(site)
      expect((await imageIn(ui))?.props).toMatchObject(size)
      const source = await sourceIn(ui)
      expect(source).toMatchObject({ width: 192, height: 240 })
      expect(bytesIn(source)).toBe(192 * 240 * 4)
      await ui.unmount()
    }
  })

  test('gets small pictures enlarged by a whole factor, once, and large ones as they are', () => {
    const pictureOf = (width: number, height: number): Picture => {
      const pixels = Uint8Array.from({ length: width * height * 4 }, (_, i) => i % 251)
      let bytes = ''
      for (const byte of pixels) bytes += String.fromCharCode(byte)
      return { width, height, pixels, rgba: btoa(bytes), isPainted: false }
    }
    const small = pictureOf(3, 2)
    const source = desktopSource(small)
    expect(source).toMatchObject({ width: 240, height: 160 })
    const bytes = atob(source.rgba)
    expect(bytes.length).toBe(240 * 160 * 4)
    // Both sides of the edges between the squares, and the corners.
    for (const [x, y, from] of [
      [0, 0, 0], [79, 79, 0], [80, 79, 1], [159, 0, 1], [160, 0, 2], [239, 79, 2],
      [0, 80, 3], [79, 159, 3], [80, 80, 4], [239, 159, 5],
    ] as const) {
      const at = (y * 240 + x) * 4
      const pixel = [...bytes.slice(at, at + 4)].map(byte => byte.charCodeAt(0))
      expect(pixel).toEqual([...small.pixels.subarray(from * 4, from * 4 + 4)])
    }
    // The same object, so it was not made again.
    expect(desktopSource(small)).toBe(source)

    for (const [width, height, factor] of [[20, 16, 12], [32, 40, 6], [100, 120, 2], [100, 121, 1]] as const) {
      expect(desktopSource(pictureOf(width, height))).toMatchObject({ width: width * factor, height: height * factor })
    }
    // About the size of a real pet.
    const own = pictureOf(178, 194)
    expect(desktopSource(own)).toEqual({ rgba: own.rgba, width: 178, height: 194 })
  })

  test('has a larger and a smaller size for the band, in the shape of the pet', () => {
    for (const [width, height, maxRows, sizes] of [
      [20, 16, 14, [[15, 6], [10, 4]]],
      [178, 194, 14, [[11, 6], [7, 4]]],
      [192, 60, 14, [[24, 4], [16, 3]]],
      [20, 16, 5, [[13, 5], [10, 4]]],
      [20, 16, 0, [[3, 1], [3, 1]]],
    ] as const) {
      const picture = { width, height, pixels: new Uint8Array(), rgba: '', isPainted: false }
      expect(desktopBandSizes(picture, maxRows).map(({ columns, rows }) => [columns, rows])).toEqual(
        sizes.map(size => [...size]),
      )
    }
  })

  test('gets at most four pictures a second, the latest one last, and none that it has', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    const count = counted(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(frame(0), calm)
    await clock.settle()
    const ui = await $.ui.mount(DESKTOP_BAND)
    await clock.advance(1_000)
    count.redraws = 0

    const seen = new Set<string | undefined>()
    for (let n = 1; n <= 20; n++) {
      latest().write(frame(n))
      await clock.settle()
      seen.add((await sourceIn(ui))?.rgba)
      await clock.advance(50)
    }
    expect(count.redraws).toBeGreaterThan(2)
    // The fifth starts the next second.
    expect(count.redraws).toBeLessThan(6)
    expect(seen.size).toBeLessThan(5)
    await clock.advance(250)
    expect((await sourceIn(ui))?.rgba).toBe(shownPixel(20))

    await clock.advance(1_000)
    count.redraws = 0
    for (let i = 0; i < 5; i++) {
      latest().write(frame(20))
      await clock.settle()
      await clock.advance(250)
    }
    expect(count.redraws).toBe(0)
    await ui.unmount()
  })

  test('sees a new pose within a quarter of a second, and other news at once', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(frame(0), calm)
    await clock.settle()
    const ui = await $.ui.mount(DESKTOP_BAND)
    await clock.advance(1_000)
    latest().write(frame(1))
    await clock.settle()
    expect((await sourceIn(ui))?.rgba).toBe(shownPixel(1))
    // Right after a picture, a session starts to wait. The pet then stands still.
    latest().write(frame(2), stateLine({ waiting: 1, working: 0, bottles: [] }))
    await clock.settle()
    expect(await wordsOf(ui)).toEqual(['Buddy: 1 waiting for you'])
    expect((await sourceIn(ui))?.rgba).toBe(shownPixel(1))
    await clock.advance(250)
    expect((await sourceIn(ui))?.rgba).toBe(shownPixel(2))
    await ui.unmount()
  })

  test('costs the terminal no redraw', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    const count = counted(on)
    await $.session.start(START)
    latest().write(frame(0), calm)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    count.redraws = 0
    for (let n = 1; n <= 10; n++) {
      latest().write(frame(n))
      await clock.settle()
      await clock.advance(250)
    }
    expect(count.redraws).toBe(0)
    await ui.unmount()
  })

  test('leaves the level and the button their room, and the pet out where there is too little', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    // The pet and a gap take 17 columns, or 12 if it is small, the line and the button 58, the level and a
    // gap 14 or 5.
    for (const [bodyColumns, levels, columns] of [
      [89, ['Lv 6 ▰▱▱▱▱▱▱▱'], 15],
      [88, ['Lv 6'], 15],
      [75, [], 15],
      [74, [], 10],
      [70, [], 10],
      // Here the pet would cut the line, so the level has its room.
      [69, ['Lv 6'], null],
      [40, [], null],
    ] as const) {
      const ui = await $.ui.mount({ ...DESKTOP_BAND, props: { ...BAND.props, bodyColumns } })
      expect(await levelsOf(ui)).toEqual([...levels])
      expect(await wordsOf(ui)).toEqual([LINE])
      expect((await imageIn(ui))?.props.columns ?? null).toBe(columns)
      await ui.unmount()
    }
    // Without a button, its 9 columns are free.
    latest().write(calm)
    await clock.settle()
    for (const [bodyColumns, columns] of [[39, 15], [38, 10], [34, 10], [33, null]] as const) {
      const ui = await $.ui.mount({ ...DESKTOP_BAND, props: { ...BAND.props, bodyColumns } })
      expect(await wordsOf(ui)).toEqual(['Buddy: nothing waiting'])
      expect(await ui.findAll({ type: 'Button' })).toHaveLength(0)
      expect((await imageIn(ui))?.props.columns ?? null).toBe(columns)
      await ui.unmount()
    }
    const narrow = await $.ui.mount({ ...DESKTOP_PANE, props: { ...PANE.props, bodyColumns: 20 } })
    expect((await imageIn(narrow))?.props).toMatchObject({ columns: 20, rows: 8 })
    await narrow.unmount()
  })

  test('is not redrawn for a moving pet that has no room, unless the pane shows it', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    const count = counted(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(frame(0), calm)
    await clock.settle()
    const move = async (from: number) => {
      count.redraws = 0
      for (let n = from; n < from + 5; n++) {
        latest().write(frame(n))
        await clock.settle()
        await clock.advance(250)
      }
      return count.redraws
    }
    const band = await $.ui.mount({ ...DESKTOP_BAND, props: { ...BAND.props, bodyColumns: 20 } })
    expect(await imageIn(band)).toBeUndefined()
    expect(await move(1)).toBe(0)
    const pane = await $.ui.mount(DESKTOP_PANE)
    expect(await move(6)).toBeGreaterThan(3)
    expect((await sourceIn(pane))?.rgba).toBe(shownPixel(10))
    expect(await imageIn(band)).toBeUndefined()
    await pane.unmount()
    await band.unmount()
  })

  test('shows no pet that is hidden, missing or stopped', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(...WAITING)
    await clock.settle()
    const band = await $.ui.mount(DESKTOP_BAND)
    const pane = await $.ui.mount(DESKTOP_PANE)
    expect([await imageIn(band), await imageIn(pane)]).not.toContain(undefined)
    const toggle = () =>
      $.command.run({
        command: 'pet-band',
        args: '',
        origin: { kind: 'composer' },
        presentation: { isFullscreen: true, columns: 100 },
      })
    await toggle()
    expect(await imageIn(band)).toBeUndefined()
    expect(await wordsOf(band)).toEqual([])
    expect(await imageIn(pane)).toBeDefined()
    await toggle()
    expect(await imageIn(band)).toBeDefined()

    latest().exit(1)
    await clock.settle()
    for (const ui of [band, pane]) {
      expect(await imageIn(ui)).toBeUndefined()
      expect(await wordsOf(ui)).toHaveLength(1)
      await ui.unmount()
    }
  })

  test('shows only text while the program is missing', SLOW, async ($, on) => {
    const { clock } = engine(on, { installed: () => false })
    await $.session.start({ ...START, surface: 'desktop' })
    await clock.settle()
    for (const site of [DESKTOP_BAND, DESKTOP_PANE]) {
      const ui = await $.ui.mount(site)
      expect(await imageIn(ui)).toBeUndefined()
      expect(await wordsOf(ui)).toHaveLength(1)
      await ui.unmount()
    }
  })

  test('shows no species for a pet that cannot be read', { ...SLOW, options: { pet: 'nobody' } }, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(...NO_PET)
    await clock.settle()
    for (const [site, text] of [
      [DESKTOP_BAND, 'Buddy: nothing waiting · 2 working'],
      [DESKTOP_PANE, 'nothing waiting · 2 working'],
    ] as const) {
      const ui = await $.ui.mount(site)
      expect(await imageIn(ui)).toBeUndefined()
      expect(await wordsOf(ui)).toEqual([text])
      await ui.unmount()
    }
  })

  test('is the only surface besides the terminal that gets a picture', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start({ ...START, surface: 'desktop' })
    latest().write(...WAITING)
    await clock.settle()
    for (const surface of ['vscode', 'mobile'] as const) {
      for (const site of [BAND, PANE]) {
        const ui = await $.ui.mount({ ...site, surface })
        expect(await imageIn(ui)).toBeUndefined()
        await ui.unmount()
      }
    }
  })
})

describe('the hatched Buddy', () => {
  const buddyLine = (name: unknown) => `${JSON.stringify({ v: 1, type: 'buddy', name })}\n`
  const TEXT = '1 waiting for you · 1 finished · 1 working'
  /** The band as one line. */
  const LOW = { ...BAND, props: { ...BAND.props, maxRows: 7 } }
  const wide = (bodyColumns: number, site: object = LOW) =>
    ({ ...site, props: { ...LOW.props, bodyColumns } }) as typeof BAND

  test('has its name in the line of the band, on every surface', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...HATCHED)
    await clock.settle()
    for (const site of [LOW, ...(['desktop', 'vscode', 'mobile'] as const).map(surface => ({ ...BAND, surface }))]) {
      const ui = await $.ui.mount(site)
      expect(await wordsOf(ui)).toEqual(['Momo: nothing waiting · 2 working'])
      await ui.unmount()
    }
    // Beside the pet in the terminal there is no name, as before.
    const ui = await $.ui.mount(BAND)
    expect(await wordsOf(ui)).toEqual(['nothing waiting · 2 working'])
    expect(decode((await ui.find({ type: 'Raster' }))?.props.cells, 20, 8)).toEqual(recorded(HATCHED.at(-1)))
    await ui.unmount()
  })

  test('changes its name in a drawing that is open, and may be gone again', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(LOW)
    for (const [name, shown] of [[undefined, 'Buddy'], ['Momo', 'Momo'], ['Kiki', 'Kiki'], [null, 'Buddy']]) {
      if (name !== undefined) latest().write(buddyLine(name))
      await clock.settle()
      expect(await wordsOf(ui)).toEqual([`${shown}: nothing waiting · 2 working`])
    }
    await ui.unmount()
  })

  test('gives its name to the pane, also to one that is open', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on)
    const titles: (string | undefined)[] = []
    const pane = { isPlaced: true, title: '' }
    on('ui.panes', () => ({
      value: titles.length > 0 ? [{ id: 'buddy', ...pane, isShown: true, isFocused: false }] : [],
    }))
    on('ui.open', (_, e) => {
      titles.push(e.title)
      pane.title = e.title ?? ''
      return { value: { isPlaced: true } }
    })
    await $.session.start(START)
    latest().write(...CALM, buddyLine('Early'))
    await clock.settle()
    // Nobody asked for the pane yet.
    expect(titles).toEqual([])
    const open = () =>
      $.command.run({
        command: 'pet',
        args: '',
        origin: { kind: 'composer' },
        presentation: { isFullscreen: true, columns: 160 },
      })
    // What the model may read never holds the name, which can come from another device.
    expect((await open()).text).toBe('Buddy is in the pane.')
    expect(titles).toEqual(['Early'])
    latest().write(buddyLine('Momo'), ...framesOf(CALM))
    await clock.settle()
    expect(titles).toEqual(['Early', 'Momo'])
    latest().write(stateLine({ waiting: 1, working: 0, bottles: [] }))
    await clock.settle()
    expect(titles).toHaveLength(2)
    // A stream that starts again without a name takes the old one off the pane.
    latest().exit(1)
    await clock.settle()
    for (let i = 0; i < 60 && children.length === 1; i++) await clock.advance(1_000)
    expect(children).toHaveLength(2)
    latest().write(...CALM)
    await clock.settle()
    expect(titles).toEqual(['Early', 'Momo', 'Buddy'])
    // One that waits for room is not asked for again.
    pane.isPlaced = false
    latest().write(buddyLine('Kiki'))
    await clock.settle()
    expect(titles).toHaveLength(3)
    // Once it has room, its own drawing asks for the new name, once.
    pane.isPlaced = true
    for (let i = 0; i < 2; i++) {
      const shown = await $.ui.mount({ ...PANE, props: { ...PANE.props, title: 'Buddy' } })
      await clock.settle()
      expect(titles).toEqual(['Early', 'Momo', 'Buddy', 'Kiki'])
      await shown.unmount()
    }
  })

  test('has a name that gives way to the news', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, buddyLine('Maximiliane the Great'))
    await clock.settle()
    // The text takes 42 columns, the button 9, the colon and a space 2. A name has 5 to 12.
    for (const [columns, name] of [[100, 'Maximiliane…'], [65, 'Maximiliane…'], [64, 'Maximilian…'], [58, 'Maxi…'], [40, 'Maxi…']] as const) {
      const ui = await $.ui.mount(wide(columns))
      expect(await wordsOf(ui)).toEqual([`${name}: ${TEXT}`])
      expect(await ui.findAll({ type: 'Button' })).toHaveLength(1)
      await ui.unmount()
    }
    // It never costs the desktop its picture, which needs 70 columns under any name.
    for (const [columns, name, pets] of [[70, 'Maxi…', 1], [69, 'Maximiliane…', 0]] as const) {
      const ui = await $.ui.mount(wide(columns, { ...BAND, surface: 'desktop' }))
      expect(await ui.findAll({ type: 'Image' })).toHaveLength(pets)
      expect((await wordsOf(ui))[0]).toBe(`${name}: ${TEXT}`)
      await ui.unmount()
    }
    // A character of two columns is not cut in half.
    latest().write(buddyLine('もももももももも'))
    await clock.settle()
    const ui = await $.ui.mount(wide(40))
    expect(await wordsOf(ui)).toEqual([`もも…: ${TEXT}`])
    await ui.unmount()
  })

  test('has a name that is only text, whatever it holds', () => {
    const nameIn = (name: unknown) => {
      const [message] = new Lines().push(buddyLine(name))
      return message?.type === 'buddy' ? message.name : undefined
    }
    expect(nameIn('Momo')).toBe('Momo')
    expect(nameIn('<Text>*[x](y)*</Text>')).toBe('<Text>*[x](y)*</Text>')
    expect(nameIn('a\x1b[2J\n\x07b\x9bc\u2028')).toBe('a[2Jbc')
    // It cannot turn the text beside it around.
    expect(nameIn('\u202eomoM\u2066')).toBe('omoM')
    expect(nameIn('x\ud83d')).toBe('x')
    expect(nameIn('🦊'.repeat(40))).toBe('🦊'.repeat(32))
    expect(nameIn(null)).toBe(null)
    for (const empty of ['', '  ', '\x00\n']) expect(nameIn(empty)).toBe(null)
    for (const wrong of [7, {}, undefined]) expect(() => new Lines().push(buddyLine(wrong))).toThrow('without a name')
  })

  test('looks like markup without being any', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...CALM, buddyLine('<b>*x*</b>'))
    await clock.settle()
    const ui = await $.ui.mount(LOW)
    expect(await wordsOf(ui)).toEqual(['<b>*x*</b>: nothing waiting · 2 working'])
    await ui.unmount()
  })

  for (const species of ['sprout', 'pebble']) {
    test(`gives way to ${species} from the options`, { ...SLOW, options: { species } }, async ($, on) => {
      const { clock, latest } = engine(on)
      await $.session.start(START)
      await clock.settle()
      expect(latest().argv).toEqual(['buddy', 'frames', '--species', species])
    })
  }
})

describe('the level', () => {
  const BAR = 'Lv 6 ▰▱▱▱▱▱▱▱'
  const XP = '1610 XP, 490 more for level 7'
  const calm = stateLine({ waiting: 0, working: 0, bottles: [] })

  test('stands in the band beside the button, and below the line when there is none', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await levelsOf(ui)).toEqual([BAR])
    expect(await wordsOf(ui)).toEqual([ASK, DONE])
    // It takes no line from the bottles, however many there are.
    const bottles = Array.from({ length: 11 }, (_, n) => bottle(n, true))
    latest().write(stateLine({ waiting: 11, working: 0, bottles }))
    await clock.settle()
    expect(await wordsOf(ui)).toHaveLength(7)
    expect(await levelsOf(ui)).toEqual([BAR])
    latest().write(calm)
    await clock.settle()
    expect(await wordsOf(ui)).toEqual(['nothing waiting'])
    expect(await levelsOf(ui)).toEqual([BAR])
    expect(await ui.findAll({ type: 'Button' })).toHaveLength(0)
    await ui.unmount()

    // Of the text's columns, the button and a gap take 9, the level 4 to 13.
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    for (const [room, wanted] of [[22, [BAR]], [21, ['Lv 6']], [13, ['Lv 6']], [12, []]] as const) {
      const ui = await $.ui.mount({ ...BAND, props: { ...BAND.props, bodyColumns: 22 + room } })
      expect(await ui.find({ type: 'Raster' })).toBeDefined()
      expect(await levelsOf(ui)).toEqual([...wanted])
      await ui.unmount()
    }
    // Without room for the pet it stays in the one line, and a collapsed band has none.
    const line = 'Buddy: 1 waiting for you · 1 finished · 1 working'
    const width = line.length + 1 + 9
    for (const [props, wanted] of [
      [{ maxRows: 7 }, [BAR]],
      [{ maxRows: 7, bodyColumns: width + 13 }, [BAR]],
      [{ maxRows: 7, bodyColumns: width + 12 }, ['Lv 6']],
      [{ maxRows: 7, bodyColumns: width + 3 }, []],
      [{ isCollapsed: true }, []],
    ] as const) {
      const ui = await $.ui.mount({ ...BAND, props: { ...BAND.props, ...props } })
      expect(await wordsOf(ui)).toEqual([line])
      expect(await levelsOf(ui)).toEqual([...wanted])
      await ui.unmount()
    }
  })

  test('stands in the pane with the XP, in the rows the bottles leave', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    // The pet takes 8 rows and a blank one, the bottles and the button three.
    for (const [bodyColumns, bodyRows, wanted] of [
      [60, 30, [BAR, XP]],
      [30, 30, [BAR, XP]],
      [60, 13, [BAR, XP]],
      [30, 13, [BAR]],
      [60, 12, []],
    ] as const) {
      const props = { ...PANE.props, bodyColumns, scroll: { offset: 0, bodyRows } }
      const ui = await $.ui.mount({ ...PANE, props })
      expect(await levelsOf(ui)).toEqual([...wanted])
      expect(await textsOf(ui)).toHaveLength(2)
      expect(await ui.findAll({ type: 'Button' })).toHaveLength(1)
      await ui.unmount()
    }
  })

  test('is a progress bar in the pane of other surfaces, and text in their band', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...WAITING, levelLine(6, 1610))
    await clock.settle()
    for (const surface of ['desktop', 'vscode', 'mobile'] as const) {
      const band = await $.ui.mount({ ...BAND, surface })
      expect(await levelsOf(band)).toEqual([BAR])
      await band.unmount()
      const pane = await $.ui.mount({ ...PANE, surface })
      if (surface === 'mobile') {
        const bar = await pane.find({ type: 'Progress' })
        expect(bar?.props).toMatchObject({ label: 'Level 6', valueText: XP })
        // The kit gives it as a share of `max`.
        expect(bar?.props.value).toBe(110 / 600)
      } else {
        // The kit gives the parts these surfaces draw: a line and a bar that is filled to 110 of 600.
        expect(await pane.find({ type: 'Text', text: `Level 6 ${XP}` })).toBeDefined()
        expect((await pane.findAll({ type: 'Box' })).map(({ props }) => props.width)).toContain('18%')
      }
      await pane.unmount()
    }
  })

  test('is missing with a program from before it, and everything else is there', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...withoutLevel(WAITING))
    await clock.settle()
    for (const surface of ['terminal', 'desktop', 'mobile'] as const) {
      for (const site of [BAND, PANE]) {
        const ui = await $.ui.mount({ ...site, surface })
        expect(await levelsOf(ui)).toEqual([])
        expect(await ui.find({ type: 'Progress' })).toBeUndefined()
        if (surface === 'terminal') expect(await wordsOf(ui)).toEqual([ASK, DONE])
        expect(await ui.findAll({ type: 'Button' })).toHaveLength(1)
        await ui.unmount()
      }
    }
  })

  test('is announced for ten seconds when it rose, and not at the start', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...framesOf(CALM), levelLine(6, 2090), calm)
    await clock.settle()
    const band = await $.ui.mount(BAND)
    const pane = await $.ui.mount(PANE)
    expect(await levelsOf(band)).toEqual(['Lv 6 ▰▰▰▰▰▰▰▱'])

    latest().write(levelLine(7, 2100, true))
    await clock.settle()
    expect(await levelsOf(band)).toEqual(['Level 7!'])
    expect((await band.find({ type: 'Text', text: 'Level 7!' }))?.props).toMatchObject({ color: 'success', bold: true })
    expect(await levelsOf(pane)).toEqual(['Level 7!', '2100 XP, 700 more for level 8'])
    const phone = await $.ui.mount({ ...PANE, surface: 'mobile' })
    expect((await phone.find({ type: 'Progress' }))?.props).toMatchObject({ label: 'Level 7!', color: 'success' })
    await phone.unmount()

    // A session that needs the user takes its place at once, beside the news.
    await clock.advance(4_000)
    latest().write(...WAITING.filter(line => !line.includes('"level"')), levelLine(7, 2115))
    await clock.settle()
    expect(await wordsOf(band)).toEqual([ASK, DONE])
    expect((await textsOf(band))[0]?.props.bold).toBe(true)
    expect(await band.findAll({ type: 'Button' })).toHaveLength(1)
    expect(await levelsOf(band)).toEqual(['Level 7!'])
    expect(await wordsOf(pane)).toEqual([ASK, DONE])

    await clock.advance(5_999)
    expect(await levelsOf(band)).toEqual(['Level 7!'])
    await clock.advance(1)
    expect(await levelsOf(band)).toEqual(['Lv 7 ▱▱▱▱▱▱▱▱'])
    expect((await band.find({ type: 'Text', text: 'Lv 7' }))?.props).toMatchObject({ dimColor: true })
    await pane.unmount()
    await band.unmount()
  })

  test('has a full moment for each new one', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...framesOf(CALM), levelLine(1, 0), calm, levelLine(2, 100, true))
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    await clock.advance(9_000)
    latest().write(levelLine(4, 600, true))
    await clock.settle()
    await clock.advance(9_999)
    expect(await levelsOf(ui)).toEqual(['Level 4!'])
    await clock.advance(1)
    expect(await levelsOf(ui)).toEqual(['Lv 4 ▱▱▱▱▱▱▱▱'])
    await ui.unmount()
  })

  test('is hidden with the band, also while it is news', SLOW, async ($, on) => {
    const { clock, latest } = engine(on, { stored: { isBandOff: true } })
    await $.session.start(START)
    latest().write(...CALM, levelLine(2, 100, true))
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await levelsOf(ui)).toEqual([])
    expect(await wordsOf(ui)).toEqual([])
    await ui.unmount()
  })

  test('of the wrong shape is refused', () => {
    const good = JSON.parse(levelLine(6, 1610))
    expect(new Lines().push(`${JSON.stringify(good)}\n`)).toHaveLength(1)
    for (const wrong of [{ level: '6' }, { xp: -1 }, { xp: 1499 }, { xp: 2100 }, { next_level_xp: null }, { rose: 1 }]) {
      expect(() => new Lines().push(`${JSON.stringify({ ...good, ...wrong })}\n`)).toThrow('wrong shape')
    }
  })
})

describe('opening', () => {
  const SESSION = '00000000-0000-4000-8000-0000000000aa'
  const [OPENED = '', AGAIN = ''] = ANSWERS
  const EVENT = JSON.parse(OPENED).id
  const TOLD = 'claude · buddy · laptop — waiting for you · 2m ago.'
  type Answer = { exitCode: number; stdout: string } | Error
  const says = (stdout: string, exitCode = 0) => ({ exitCode, stdout })

  /** A live pet, and a `buddy open` that gives these answers. */
  async function desk($: Engine, on: On, answers: Answer[], lines = WAITING, session = SESSION) {
    const world = engine(on)
    const runs: { argv: readonly string[]; timeoutMs?: number }[] = []
    const toasts: (string | undefined)[] = []
    const gate = { wait: Promise.resolve() }
    on('session.id', () => ({ value: session }))
    on('process.run', async (_, e) => {
      runs.push({ argv: e.argv, timeoutMs: e.init?.timeoutMs })
      await gate.wait
      const answer = answers.shift() ?? new Error('no answer left')
      if (answer instanceof Error) throw answer
      return { value: { ...answer, stderr: '', isStdoutTruncated: false, isStderrTruncated: false } }
    })
    on('ui.toast', (_, e) => {
      toasts.push(e.text)
      return { value: undefined }
    })
    await $.session.start(START)
    world.latest().write(...lines)
    await world.clock.settle()
    const open = () =>
      $.command.run({
        command: 'pet-open',
        args: '',
        origin: { kind: 'composer' },
        presentation: { isFullscreen: true, columns: 100 },
      })
    return { ...world, runs, toasts, gate, open }
  }

  test('with /pet-open runs the program of the stream and says what happened', SLOW, async ($, on) => {
    const { runs, open } = await desk($, on, [says(OPENED)])
    const { text, isTextDisplayOnly } = await open()
    expect(text).toBe(`Opened: ${TOLD} It runs on another device.`)
    // Names from another device are no business of the model.
    expect(isTextDisplayOnly).toBe(true)
    expect(runs).toEqual([{ argv: ['buddy', 'open', `--from=${SESSION}`], timeoutMs: 10_000 }])
  })

  test('with the button of the band and the pane does the same on every surface', SLOW, async ($, on) => {
    const surfaces = ['terminal', 'desktop', 'vscode', 'mobile'] as const
    const { clock, runs, toasts } = await desk($, on, surfaces.flatMap(() => [says(OPENED), says(OPENED)]))
    for (const surface of surfaces) {
      for (const site of [BAND, PANE]) {
        const ui = await $.ui.mount({ ...site, surface })
        await ui.press({ key: 'open' })
        await ui.unmount()
        await clock.advance(500)
      }
    }
    expect(runs).toHaveLength(8)
    expect(toasts).toEqual(runs.map(() => `Opened: ${TOLD} It runs on another device.`))
  })

  test('takes a double click on the button as one press, also after a quick answer', SLOW, async ($, on) => {
    const { clock, runs, toasts } = await desk($, on, [says(OPENED), says(OPENED)])
    const ui = await $.ui.mount(BAND)
    await ui.press({ key: 'open' })
    await clock.advance(499)
    await ui.press({ key: 'open' })
    expect(runs).toHaveLength(1)
    expect(toasts).toHaveLength(1)
    await clock.advance(500)
    await ui.press({ key: 'open' })
    expect(runs).toHaveLength(2)
    await ui.unmount()
  })

  test('has a button only while there is something to open', SLOW, async ($, on) => {
    const { clock, latest } = await desk($, on, [], CALM)
    const buttons = async (site: typeof BAND | typeof PANE) => {
      const ui = await $.ui.mount(site)
      const found = await ui.findAll({ type: 'Button' })
      await ui.unmount()
      return found.length
    }
    expect([await buttons(BAND), await buttons(PANE)]).toEqual([0, 0])
    // Every bottle was opened, but a session still waits.
    latest().write(stateLine({ waiting: 1, working: 0, bottles: [] }))
    await clock.settle()
    expect([await buttons(BAND), await buttons(PANE)]).toEqual([1, 1])
    // Without room for the pet it stands beside the line, and a collapsed band has none.
    expect(await buttons({ ...BAND, props: { ...BAND.props, maxRows: 7 } } as never)).toBe(1)
    expect(await buttons({ ...BAND, props: { ...BAND.props, isCollapsed: true } } as never)).toBe(0)
  })

  test('twice at once opens one bottle', SLOW, async ($, on) => {
    const { runs, gate, open } = await desk($, on, [says(OPENED), says(AGAIN)])
    let release = () => {}
    gate.wait = new Promise(resolve => (release = resolve))
    const both = [open(), open()]
    await Promise.resolve()
    release()
    const [first, second] = await Promise.all(both)
    expect(first?.text).toBe(second?.text)
    expect(runs).toHaveLength(1)
    expect((await open()).text).toBe(`Still waiting: ${TOLD} It runs on another device.`)
    expect(runs).toHaveLength(2)
  })

  test('names the last event for a minute, and only one with an ID like Buddy\'s', SLOW, async ($, on) => {
    const forged = JSON.stringify({ ...JSON.parse(OPENED), id: '--from=x' })
    const { clock, runs, open } = await desk($, on, [
      says(OPENED), says(AGAIN), says(forged), says(ODD_ANSWER[0] ?? ''), says(OPENED), says(OPENED),
    ])
    for (let i = 0; i < 5; i++) await open()
    await clock.advance(60_000)
    await open()
    const after = `--after=${EVENT}`
    expect(runs.map(({ argv }) => argv[3])).toEqual([undefined, after, after, undefined, undefined, undefined])
  })

  test('leaves out a session ID of another shape', SLOW, async ($, on) => {
    const { runs, open } = await desk($, on, [says(OPENED)], WAITING, '--help')
    await open()
    expect(runs[0]?.argv).toEqual(['buddy', 'open'])
  })

  test('explains why nothing was opened', SLOW, async ($, on) => {
    const answers: [Answer, string][] = [
      [says(NO_ANSWER[0] ?? ''), 'Nothing waiting · 2 working'],
      [says('', 1), 'The bottle could not be opened. Run `buddy open` in a terminal to see why.'],
      // An older program does not know the command.
      [says('', 2), '`buddy open` did not work (is buddy up to date?)'],
      [says('{"v":2,"type":"opened"}'), '`buddy open` did not work (is buddy up to date?)'],
      [new Error('timed out'), '`buddy open` did not answer.'],
    ]
    const { runs, open } = await desk($, on, answers.map(([answer]) => answer))
    for (const [, told] of answers) expect((await open()).text).toBe(told)
    // It never tries another program, which could open a second bottle.
    expect(runs.map(({ argv }) => argv[0])).toEqual(answers.map(() => 'buddy'))
  })
  test('without a stream runs nothing', SLOW, async ($, on) => {
    const { clock, latest, runs, open } = await desk($, on, [])
    latest().exit(1)
    await clock.settle()
    expect((await open()).text).toMatch(/^Buddy: .*is buddy up to date/)
    expect(runs).toEqual([])
  })

  test('says where it went, or why not', () => {
    const where = (jump: string, terminal?: string) => {
      const answer = parse(JSON.stringify({ ...JSON.parse(OPENED), jump, terminal }))
      return 'where' in answer ? answer.where : ''
    }
    expect(where('done', 'rex')).toBe('Went to its pane.')
    expect(where('failed', 'rex')).toMatch(/^Rex did not .* Remote Control/)
    expect(where('failed', 'tmux')).toMatch(/^Its terminal did not/)
    expect(where('here')).toBe('That is this session.')
    expect(where('unknown')).toBe('Its pane is not known.')
    for (const wrong of [{ lines: [] }, { lines: [1] }, { type: 'song' }, { type: 'nothing', working: '2' }]) {
      expect(() => parse(JSON.stringify({ ...JSON.parse(OPENED), ...wrong }))).toThrow('unknown answer')
    }
  })
})

describe('a pet of the user\'s own', () => {
  const OPTIONS = { ...SLOW, options: { pet: ' block ' } }
  /** The pictures in recorded lines, in the order they are shown. */
  const shown = (lines: string[]): Picture[] =>
    new Lines().push(lines.join('')).flatMap(message => (message.type === 'frame' ? [message.picture] : []))
  const shows = OWN_PET.filter(line => line.includes('"show"'))

  test('is a mosaic at the size of the band and the pane, moved by repaints', OPTIONS, async ($, on) => {
    const { clock, latest, blits } = engine(on)
    await $.session.start(START)
    expect(latest().argv).toEqual(['buddy', 'frames', '--pet=block'])
    latest().write(...OWN_PET)
    await clock.settle()
    const [first, second] = shown(OWN_PET)
    if (!first || !second) throw new Error('nothing recorded')
    // 32 by 40 pixels are 16 columns at 10 rows.
    for (const [site, size] of [
      [BAND, { columns: 16, rows: 10 }],
      [{ ...BAND, props: { ...BAND.props, maxRows: 9 } }, { columns: 13, rows: 8 }],
      [PANE, { columns: 32, rows: 20 }],
    ] as const) {
      const ui = await $.ui.mount(site)
      const raster = await ui.find({ type: 'Raster' })
      expect(raster?.props).toMatchObject(size)
      expect(raster?.props.cells).toBe(cells(second, size))
      blits.length = 0
      latest().write(...shows.slice(0, 2))
      await clock.settle()
      const pets = blits.filter(blit => blit.key === 'pet')
      expect(pets.at(-1)?.cells).toBe(cells(second, size))
      expect(await wordsOf(ui)).toEqual([ASK, DONE])
      await ui.unmount()
    }
    const narrow = await $.ui.mount({ ...PANE, props: { ...PANE.props, bodyColumns: 15 } })
    expect(await narrow.find({ type: 'Raster' })).toBeUndefined()
    await narrow.unmount()
  })

  test('is drawn without the option too, if the program chooses it', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    expect(latest().argv).toEqual(['buddy', 'frames'])
    latest().write(...OWN_PET)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    const raster = await ui.find({ type: 'Raster' })
    expect(raster?.props).toMatchObject({ columns: 16, rows: 10 })
    expect(raster?.props.cells).toBe(cells(shown(OWN_PET)[1] ?? null!, { columns: 16, rows: 10 }))
    await ui.unmount()
  })

  test('becomes an image once the terminal takes one, and a mosaic when it no longer does', OPTIONS, async ($, on) => {
    const { clock, latest, blits, screen } = engine(on)
    await $.session.start(START)
    latest().write(...OWN_PET)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    // Never the words of an image that is not there, and no redraw for asking.
    for (let i = 0; i < 20; i++) latest().write(...shows)
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    const [invisible] = await ui.findAll({ type: 'Image' })
    expect(invisible?.props).toMatchObject({ key: 'probe', columns: 1, rows: 1, alt: ' ' })
    expect(blits.filter(blit => blit.key === 'probe').length).toBeLessThan(30)

    screen.showsImages = true
    for (let i = 0; i < 10; i++) latest().write(...shows)
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeUndefined()
    const images = await ui.findAll({ type: 'Image' })
    expect(images).toHaveLength(1)
    expect(images[0]?.props).toMatchObject({ key: 'pet', columns: 16, rows: 10, alt: 'Buddy' })
    blits.length = 0
    latest().write(...shows.slice(0, 2))
    await clock.settle()
    expect(blits.at(-1)).toEqual({ requestId: 'band', key: 'pet', rgba: shown(OWN_PET)[1]?.rgba })

    // Another drawing in the same terminal does not start over.
    const pane = await $.ui.mount(PANE)
    expect(await pane.find({ type: 'Raster' })).toBeUndefined()
    await pane.unmount()

    screen.showsImages = false
    for (let i = 0; i < 10; i++) latest().write(...shows)
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    await ui.unmount()
  })

  test('that never moves becomes an image too', OPTIONS, async ($, on) => {
    const { clock, latest, blits, screen } = engine(on)
    screen.showsImages = true
    await $.session.start(START)
    // One picture, shown once, the level and the state. Nothing after them.
    latest().write(...OWN_PET.slice(0, 4))
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    expect(blits).toHaveLength(0)
    await clock.advance(250)
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeUndefined()
    expect((await ui.findAll({ type: 'Image' }))[0]?.props).toMatchObject({ key: 'pet', alt: 'Buddy' })
    // Once it is an image, nothing more is asked.
    blits.length = 0
    await clock.advance(10_000)
    expect(blits).toHaveLength(0)
    await ui.unmount()
  })

  test('that cannot be read leaves the species and says why', OPTIONS, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    latest().write(...NO_PET)
    await clock.settle()
    const why = 'pet nobody not shown: pet.json is missing'
    const ui = await $.ui.mount(BAND)
    expect((await ui.find({ type: 'Raster' }))?.props).toMatchObject({ columns: 20, rows: 8 })
    expect(await ui.find({ type: 'Image' })).toBeUndefined()
    expect(await wordsOf(ui)).toEqual(['nothing waiting · 2 working', why])
    // It takes a line of its own from many bottles.
    const bottles = Array.from({ length: 9 }, (_, n) => bottle(n, true))
    latest().write(stateLine({ waiting: 9, working: 0, bottles }))
    await clock.settle()
    expect((await wordsOf(ui)).slice(-2)).toEqual(['+4 more', why])
    await ui.unmount()
    // Without room for all of it, the reason is what matters.
    const narrow = await $.ui.mount({ ...BAND, props: { ...BAND.props, bodyColumns: 20 + 2 + 30 } })
    expect((await wordsOf(narrow)).at(-1)).toBe('pet.json is missing')
    await narrow.unmount()
  })
})

describe('the mosaic', () => {
  const OWN = 0x01000000
  /** A painted picture whose pixels come from a function, `null` for an empty one. */
  const painted = (width: number, height: number, colorAt: (x: number, y: number) => number | null): Picture => {
    const pixels = Uint8Array.from({ length: width * height * 4 }, (_, i) => {
      const color = colorAt(Math.floor(i / 4) % width, Math.floor(i / 4 / width))
      if (color === null) return 0
      return i % 4 === 3 ? 255 : (color >> (16 - (i % 4) * 8)) & 255
    })
    return { width, height, pixels, rgba: '', isPainted: true }
  }
  const drawn = (picture: Picture, columns: number, rows: number) => {
    const bytes = Uint8Array.from(atob(cells(picture, { columns, rows })), c => c.charCodeAt(0))
    return [...new Uint32Array(bytes.buffer)]
  }

  test('picks the character whose shape fits, and leaves the rest to the terminal', () => {
    const red = 0xff0000
    for (const [code, isRed] of [
      [0x259a, (x, y) => x < 4 === y < 8],
      [0x2598, (x, y) => x < 4 && y < 8],
      [0x2590, x => x >= 4],
      [0x2582, (_, y) => y >= 12],
      [0x258b, x => x < 5],
    ] as [number, (x: number, y: number) => boolean][]) {
      expect(drawn(painted(8, 16, (x, y) => (isRed(x, y) ? red : null)), 1, 1)).toEqual([code, red, OWN])
    }
    expect(drawn(painted(8, 16, () => red), 1, 1)).toEqual([0x20, OWN, red])
    expect(drawn(painted(8, 16, () => null), 1, 1)).toEqual([0x20, OWN, OWN])
  })

  test('gives a cell two colors and never an empty foreground', () => {
    const [code, front, back] = drawn(painted(8, 16, (_, y) => (y < 8 ? 0xff0000 : 0x0000ff)), 1, 1)
    expect([code, front, back]).toEqual([0x2580, 0xff0000, 0x0000ff])
    const noise = painted(178, 194, (x, y) => ((x * y) % 7 < 2 ? null : (x * 7919 + y * 104729) & 0xffffff))
    const words = drawn(noise, 37, 20)
    for (let i = 0; i < words.length; i += 3) {
      const [code = 0, front = 0, back = 0] = words.slice(i, i + 3)
      expect(code === 0x20 || (code >= 0x2580 && code <= 0x259f)).toBe(true)
      expect(code === 0x20 || front < OWN).toBe(true)
      expect(front <= OWN && back <= OWN).toBe(true)
    }
  })

  test('keeps the shape of the pet, and below the pairs of colors a terminal gets', () => {
    expect(fit({ width: 178, height: 194 }, { columns: 20, rows: 10 })).toEqual({ columns: 18, rows: 10 })
    expect(fit({ width: 192, height: 1 }, { columns: 20, rows: 10 })).toEqual({ columns: 20, rows: 1 })
    for (const [width, height] of [[1, 1], [192, 208], [192, 100], [50, 208]] as const) {
      const picture = painted(width, height, () => 0)
      const areas = [bandSizes(picture)[0], paneSize(picture, { columns: 500, rows: 200 })]
      expect(areas.reduce((sum, size) => sum + (size ? size.columns * size.rows : 0), 0)).toBeLessThan(1024)
    }
  })
})

describe('the stream', () => {
  test('may be cut anywhere', () => {
    const output = [...CALM, ...WAITING].join('')
    const whole = new Lines().push(output)
    expect(whole).toHaveLength(10)
    for (const size of [1, 2, 7, 1000, 1709]) {
      const lines = new Lines()
      const messages = []
      for (let i = 0; i < output.length; i += size) messages.push(...lines.push(output.slice(i, i + size)))
      expect(messages).toEqual(whole)
    }
  })

  test('reaches the screen when it arrives in odd pieces', SLOW, async ($, on) => {
    const { clock, latest } = engine(on)
    await $.session.start(START)
    const output = WAITING.join('')
    for (let i = 0; i < output.length; i += 97) latest().write(output.slice(i, i + 97))
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    const raster = await ui.find({ type: 'Raster' })
    expect(decode(raster?.props.cells, 20, 8)).toEqual(recorded(framesOf(WAITING).at(-1)))
    expect((await ui.find({ type: 'Text' }))?.text).toBe(ASK)
    await ui.unmount()
  })

  test('of another version or program is refused, a new type of message is skipped', () => {
    expect(new Lines().push('{"v":1,"type":"song"}\n')).toEqual([])
    for (const line of ['{"v":2,"type":"state"}\n', 'usage: buddy\n', WAITING[0]?.replace('"height":16', '"height":17')]) {
      expect(() => new Lines().push(String(line))).toThrow()
    }
    expect(() => new Lines().push('x'.repeat(2_000_000))).toThrow('endless line')
  })

  test('sends a picture once and then names it', () => {
    const lines = new Lines()
    const [first, second, third] = lines.push(OWN_PET.join('')).flatMap(m => (m.type === 'frame' ? [m.picture] : []))
    expect(first).toMatchObject({ width: 32, height: 40, isPainted: true })
    expect(second?.rgba).not.toBe(first?.rgba)
    // The same object, or its mosaic would be made again.
    expect(third === first).toBe(true)
    for (const wrong of ['{"v":1,"type":"show","picture":99}\n', '{"v":1,"type":"picture","id":1,"width":2,"height":2,"pixels":"AAAA"}\n', '{"v":1,"type":"notice"}\n']) {
      expect(() => new Lines().push(wrong)).toThrow()
    }
  })

  test('with a state or a bottle of the wrong shape is refused', () => {
    const news = { waiting: 0, working: 0, bottles: [bottle(1, true)] }
    expect(new Lines().push(stateLine(news))).toHaveLength(1)
    for (const wrong of [
      { waiting: undefined },
      { working: '2' },
      { waiting: -1 },
      { bottles: undefined },
      { bottles: [null] },
      { bottles: [{ ...bottle(1, true), lines: undefined }] },
      { bottles: [{ ...bottle(1, true), lines: [1] }] },
      { bottles: [{ ...bottle(1, true), urgent: 'yes' }] },
    ]) {
      expect(() => new Lines().push(stateLine({ ...news, ...wrong }))).toThrow('wrong shape')
    }
  })

  test('has empty halves on the terminal background', () => {
    const red = [255, 0, 0, 255]
    const none = [0, 0, 0, 0]
    // Columns: upper half, lower half, both, neither.
    const pixels = Uint8Array.from([red, none, red, none, none, red, red, none].flat())
    const bytes = Uint8Array.from(atob(cells({ width: 4, height: 2, pixels, rgba: '', isPainted: false }, { columns: 4, rows: 1 })), c => c.charCodeAt(0))
    const [color, own] = [0xff0000, 0x01000000]
    expect([...new Uint32Array(bytes.buffer)]).toEqual([
      ...[0x2580, color, own],
      ...[0x2584, color, own],
      ...[0x2580, color, color],
      ...[0x20, own, own],
    ])
  })
})

describe('the program', () => {
  test('is looked for in ~/.cargo/bin too, and told missing when it is nowhere', SLOW, async ($, on) => {
    const world = { isInstalled: false }
    const { clock, children, tried, latest } = engine(on, {
      installed: binary => world.isInstalled && binary === '/home/me/.cargo/bin/buddy',
    })
    await $.session.start(START)
    await clock.settle()
    const both = ['buddy', '/home/me/.cargo/bin/buddy']
    expect(tried).toEqual(both)
    const ui = await $.ui.mount(BAND)
    expect(await ui.find({ type: 'Raster' })).toBeUndefined()
    expect((await ui.find({ type: 'Text' }))?.text).toMatch(/^Buddy: buddy not found/)

    // The pauses grow: 1, 2, 4 and so on up to 60 seconds.
    await clock.advance(7_000)
    expect(tried).toHaveLength(8)
    // The band says it for a minute, the pane for as long as it is so.
    await clock.advance(52_999)
    expect(await wordsOf(ui)).toHaveLength(1)
    await clock.advance(1)
    expect(await wordsOf(ui)).toEqual([])
    const pane = await $.ui.mount(PANE)
    expect((await wordsOf(pane))[0]).toMatch(/^buddy not found/)
    await clock.advance(600_000)
    expect(tried.length).toBeLessThan(50)
    expect(await wordsOf(ui)).toEqual([])
    expect(await wordsOf(pane)).toHaveLength(1)
    await pane.unmount()

    world.isInstalled = true
    for (let i = 0; i < 60 && children.length === 0; i++) await clock.advance(1_000)
    latest().write(...CALM)
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeDefined()

    // Gone once more in the same session, it was told already. One that stops is still news.
    latest().exit(1)
    await clock.settle()
    expect((await wordsOf(ui))[0]).toMatch(/stopped, trying again/)
    world.isInstalled = false
    await clock.advance(60_000)
    expect(await wordsOf(ui)).toEqual([])
    await ui.unmount()
  })

  test('is taken from the options', { ...SLOW, options: { binary: '~/bin/pet', species: 'ember' } }, async ($, on) => {
    const { clock, tried, latest } = engine(on)
    await $.session.start(START)
    await clock.settle()
    expect(tried).toEqual(['/home/me/bin/pet'])
    expect(latest().argv).toEqual(['/home/me/bin/pet', 'frames', '--species', 'ember'])
  })

  test('is told the session, and started again at once when another takes its place', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on)
    const [first, second] = ['00000000-0000-4000-8000-0000000000aa', '00000000-0000-4000-8000-0000000000bb']
    let session = first
    on('session.id', () => ({ value: session }))
    // The kit takes no other answer than `skip` from a test. The mod looks only at the ID it finds afterwards.
    on('session.load', (_, e) => {
      session = e.id ?? second
      return { skip: 'not in a test' }
    })
    await $.session.start(START)
    expect(latest().argv).toEqual(['buddy', 'frames', `--from=${first}`])
    latest().write(...WAITING)
    await clock.settle()
    const ui = await $.ui.mount(BAND)

    // A rewind keeps the ID.
    await $.session.load({ id: first })
    await clock.settle()
    expect(children).toHaveLength(1)

    // `/clear` does not. The pet stays on screen in between.
    await $.session.load({})
    await clock.settle()
    expect(children).toHaveLength(2)
    expect(children[0]?.isKilled).toBe(true)
    expect(latest().argv.at(-1)).toBe(`--from=${second}`)
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    expect(await wordsOf(ui)).toEqual([ASK, DONE])
    latest().write(...CALM)
    await clock.settle()
    expect(await wordsOf(ui)).toEqual(['nothing waiting · 2 working'])
    await ui.unmount()
  })

  test('has to send a picture of its own after another session took over', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on, { installed: binary => binary === 'buddy' })
    let session = '00000000-0000-4000-8000-0000000000aa'
    on('session.id', () => ({ value: session }))
    on('session.load', () => {
      session = '00000000-0000-4000-8000-0000000000bb'
      return { skip: 'not in a test' }
    })
    await $.session.start(START)
    latest().write(...WAITING)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    await $.session.load({})
    await clock.settle()
    expect(children).toHaveLength(2)

    // A state alone does not count, although the old picture is still there.
    latest().write(stateLine({ waiting: 0, working: 0, bottles: [] }))
    await clock.advance(9_999)
    expect(children[1]?.isKilled).toBe(false)
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    expect(await wordsOf(ui)).toEqual([ASK, DONE])
    await clock.advance(1)
    await clock.settle()
    expect(children[1]?.isKilled).toBe(true)
    expect(await ui.find({ type: 'Raster' })).toBeUndefined()
    expect((await wordsOf(ui))[0]).toMatch(/stopped, trying again/)

    await clock.advance(1_000)
    expect(children).toHaveLength(3)
    latest().write(...CALM)
    await clock.settle()
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    await ui.unmount()
  })

  test('from before `--from` still shows the pet', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on)
    on('session.id', () => ({ value: '00000000-0000-4000-8000-0000000000aa' }))
    await $.session.start(START)
    children[0]?.exit(2)
    await clock.settle()
    expect(children).toHaveLength(2)
    expect(latest().argv).toEqual(['buddy', 'frames'])
    latest().write(...CALM)
    await clock.settle()
    const ui = await $.ui.mount(BAND)
    expect(await ui.find({ type: 'Raster' })).toBeDefined()
    await ui.unmount()
  })

  test('is started again when it dies, soon if it had run well', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on)
    await $.session.start(START)
    const ui = await $.ui.mount(BAND)
    for (const count of [1, 2, 3]) {
      expect(children).toHaveLength(count)
      latest().write(...WAITING)
      await clock.advance(20_000)
      expect(await ui.find({ type: 'Raster' })).toBeDefined()
      latest().exit(1)
      await clock.settle()
      expect(await ui.find({ type: 'Raster' })).toBeUndefined()
      expect((await ui.find({ type: 'Text' }))?.text).toMatch(/stopped, trying again/)
      await clock.advance(999)
      expect(children).toHaveLength(count)
      await clock.advance(1)
    }
    await ui.unmount()
  })

  test('is killed and tried again later when it does not speak this version', SLOW, async ($, on) => {
    const { clock, children } = engine(on)
    await $.session.start(START)
    children[0]?.write('{"v":2,"type":"state"}\n')
    await clock.settle()
    expect(children[0]?.isKilled).toBe(true)
    // An older buddy without this command only prints its usage and exits.
    children[1]?.exit(2)
    await clock.settle()
    expect(children).toHaveLength(2)
    const ui = await $.ui.mount(BAND)
    expect((await ui.find({ type: 'Text' }))?.text).toMatch(/up to date/)
    await clock.advance(1000)
    expect(children).toHaveLength(3)
    await ui.unmount()
  })

  test('is killed and tried again when it starts but sends no picture and state in time', SLOW, async ($, on) => {
    const { clock, children } = engine(on)
    await $.session.start(START)
    // Only a state, as a program might that hangs before its first picture.
    children[0]?.write(stateLine({ waiting: 0, working: 0, bottles: [] }))
    await clock.advance(9_999)
    expect(children[0]?.isKilled).toBe(false)
    await clock.advance(1)
    await clock.settle()
    expect(children[0]?.isKilled).toBe(true)
    // The one in ~/.cargo/bin gets the same time and says nothing at all.
    expect(children).toHaveLength(2)
    await clock.advance(10_000)
    await clock.settle()
    expect(children[1]?.isKilled).toBe(true)
    const ui = await $.ui.mount(BAND)
    expect((await ui.find({ type: 'Text' }))?.text).toMatch(/up to date/)
    await ui.unmount()
    await clock.advance(1000)
    expect(children).toHaveLength(3)
    // The pause keeps doubling, although each try took longer than a healthy run needs to count.
    await clock.advance(20_000)
    await clock.settle()
    expect(children).toHaveLength(4)
    await clock.advance(1_999)
    expect(children).toHaveLength(4)
    await clock.advance(1)
    expect(children).toHaveLength(5)
  })

  test('may stay quiet for as long as it likes once it has started', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await clock.advance(3_600_000)
    expect(children).toHaveLength(1)
    expect(latest().isKilled).toBe(false)
  })

  test('runs once per session', SLOW, async ($, on) => {
    const { clock, children, latest } = engine(on)
    await $.session.start(START)
    latest().write(...CALM)
    await $.session.attach({ surface: 'mobile', clientId: 'phone' })
    await clock.advance(100_000)
    expect(children).toHaveLength(1)
  })
})
