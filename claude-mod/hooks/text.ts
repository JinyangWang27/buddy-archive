import type { Pet } from './follow'
import type { Level } from './stream'

export type Line = { text: string; isWaiting: boolean }

const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60]|\p{Emoji_Presentation}/u

/** Columns a text takes, close enough to choose between versions of a line. */
export const widthOf = (text: string) => [...text].reduce((sum, char) => sum + (WIDE.test(char) ? 2 : 1), 0)

/** What to call it. */
export const nameOf = (pet: Pet) => (pet.link === 'live' && pet.name) || 'Buddy'

/** The columns a name gets where space is short, even if the text beside it is cut for that: those of `Buddy`. */
const LEAST_NAME = 5
/** More than this it does not get in one line with other text. */
const MOST_NAME = 12

/** Starts a line about the pet. The name is cut to the columns that are left. */
export function prefix(pet: Pet, columns: number): string {
  const name = nameOf(pet)
  const room = Math.min(MOST_NAME, Math.max(LEAST_NAME, columns - ': '.length))
  if (widthOf(name) <= room) return `${name}: `
  let short = ''
  for (const char of name) {
    if (widthOf(short + char) >= room) break
    short += char
  }
  return `${short.trimEnd()}…: `
}

/** The columns of the shortest one. */
export const LEAST_PREFIX = LEAST_NAME + ': '.length

const TROUBLE = {
  starting: 'waking up',
  missing: 'buddy not found, install it or set its path in /config',
  failing: '`buddy frames` stopped, trying again (is buddy up to date?)',
}

/** Everything in one line, for places without room for more. */
export function summary(pet: Pet): Line {
  if (pet.link !== 'live') return { text: TROUBLE[pet.link], isWaiting: false }
  const { waiting, working, bottles } = pet.news
  const finished = bottles.filter(bottle => !bottle.urgent).length
  const parts = [
    waiting > 0 ? `${waiting} waiting for you` : finished === 0 && 'nothing waiting',
    finished > 0 && `${finished} finished`,
    working > 0 && `${working} working`,
  ]
  return { text: parts.filter(Boolean).join(' · '), isWaiting: waiting > 0 }
}

/** Whether opening leads anywhere: to a bottle, or back to a session that still waits. */
export const canOpen = (pet: Pet) => pet.link === 'live' && (pet.news.bottles.length > 0 || pet.news.waiting > 0)

/** What to write beside the pet: its news, then a notice if there is one. */
export function lines(pet: Pet & { link: 'live' }, columns: number, rows: number): Line[] {
  if (pet.notice === null || rows < 2) return bottleLines(pet, columns, rows)
  return [...bottleLines(pet, columns, rows - 1), { text: noticeFor(pet.notice, columns), isWaiting: false }]
}

/** The whole notice where it fits, else only the reason, which follows its first colon. */
function noticeFor(notice: string, columns: number): string {
  const reason = notice.indexOf(': ')
  return widthOf(notice) <= columns || reason < 0 ? notice : notice.slice(reason + 2)
}

/** One line per bottle, or the summary without any. What does not fit in `rows` is counted in the last. */
function bottleLines(pet: Pet & { link: 'live' }, columns: number, rows: number): Line[] {
  const { bottles } = pet.news
  if (bottles.length === 0) return [summary(pet)]
  const isTooMany = bottles.length > rows
  const shown = isTooMany ? bottles.slice(0, Math.max(0, rows - 1)) : bottles
  const texts = shown.map(({ urgent, lines }) => ({
    text: lines.find(line => widthOf(line) <= columns) ?? lines.at(-1) ?? '',
    isWaiting: urgent,
  }))
  if (!isTooMany) return texts
  const rest = bottles.slice(shown.length)
  return [...texts, { text: `+${rest.length} more`, isWaiting: rest.some(bottle => bottle.urgent) }]
}

/** Steps of the bar beside the level, as in `buddy watch`. */
const STEPS = 8

/** The level and a bar of the way to the next one, or the news that it was reached. */
export function levelText({ level, xp, start, next }: Level, isNew: boolean): string {
  if (isNew) return `Level ${level}!`
  const steps = Math.floor(((xp - start) * STEPS) / (next - start))
  return `Lv ${level} ${'▰'.repeat(steps)}${'▱'.repeat(STEPS - steps)}`
}

/** The same in as many columns, without the bar if there are fewer, or `null`. */
export function shortLevelText(level: Level, isNew: boolean, columns: number): string | null {
  const texts = [levelText(level, isNew), `Lv ${level.level}`]
  return texts.find(text => widthOf(text) <= columns) ?? null
}

export const xpText = ({ level, xp, next }: Level) => `${xp} XP, ${next - xp} more for level ${level + 1}`
