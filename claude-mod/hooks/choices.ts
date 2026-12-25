// What the user has hidden, as `/pet-band` and `/pet-picture` leave it for every session.

import type { EngineInterface } from 'claude-code'

import type { Stage } from './follow'

/** Something that is shown or hidden in every session alike. */
export type Choice = {
  /** Its name in the store. */
  key: string
  isOff: boolean
  /** The stored choice as this session last read or wrote it. */
  wasOff: boolean
  isReading: boolean
  /** How often it was changed here, to tell that a look began before the latest change. */
  toggles: number
  /** Changes that are being saved. */
  saves: number
}

export const choice = (key: string): Choice => ({
  key,
  isOff: false,
  wasOff: false,
  isReading: false,
  toggles: 0,
  saves: 0,
})

/** Nothing tells when another session changes the store, so look this often. */
const LOOK = 3000

/** Takes over the stored choice if it changed since the last look. One look at a time, and none during a save. */
async function read($: EngineInterface, choice: Choice): Promise<void> {
  if (choice.isReading || choice.saves > 0) return
  choice.isReading = true
  const { toggles } = choice
  let isOff
  try {
    isOff = (await $.store.get(choice.key)) === true
  } catch {
    return
  } finally {
    choice.isReading = false
  }
  // The user has chosen since, so what was read is out of date.
  if (choice.toggles !== toggles) return
  // Compared with the store and not with the screen, so that a choice that could not be saved stays.
  if (choice.wasOff === isOff) return
  choice.wasOff = isOff
  if (choice.isOff === isOff) return
  choice.isOff = isOff
  $.ui.invalidate('ui.render')
}

export async function readChoices($: EngineInterface, { band, bandPicture }: Stage): Promise<void> {
  await Promise.all([read($, band), read($, bandPicture)])
}

/** Keeps looking for as long as the module is loaded. */
export function watchChoices($: EngineInterface, stage: Stage): void {
  if (stage.isWatchingChoices) return
  stage.isWatchingChoices = true
  $.clock.every(LOOK, () => void readChoices($, stage))
}

/** Changes a choice, here at once and in other sessions when they look. Says if those will not see it. */
async function toggle($: EngineInterface, choice: Choice): Promise<string> {
  const isOff = (choice.isOff = !choice.isOff)
  choice.toggles++
  $.ui.invalidate('ui.render')
  choice.saves++
  try {
    await $.store.set(choice.key, isOff)
    choice.wasOff = isOff
  } catch {
    return ' This could not be saved for other sessions.'
  } finally {
    choice.saves--
  }
  return ''
}

/** Hides or shows the band. Says what happened. */
export async function toggleBand($: EngineInterface, { band }: Stage): Promise<string> {
  const text = band.isOff ? 'Buddy is shown above the prompt.' : 'Buddy is hidden above the prompt.'
  return text + (await toggle($, band))
}

/** Hides or shows the picture in the band of terminals. Says what happened and how to undo it. */
export async function togglePicture($: EngineInterface, { band, bandPicture }: Stage): Promise<string> {
  const text = bandPicture.isOff
    ? "Buddy's picture is shown above the prompt in terminals. /pet-picture hides it."
    : "Buddy's picture is hidden above the prompt in terminals. /pet-picture shows it again."
  const hidden = band.isOff ? ' Buddy as a whole is hidden there now, and /pet-band shows it.' : ''
  return text + hidden + (await toggle($, bandPicture))
}
