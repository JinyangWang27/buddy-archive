// Whether the band is hidden, as `/pet-band` leaves it for every session.

import type { EngineInterface } from 'claude-code'

import type { Stage } from './follow'

const BAND_OFF = 'isBandOff'
/** Nothing tells when another session changes the store, so look this often. */
const LOOK = 3000

/** Takes over the stored choice if it changed since the last look. */
export async function readBand($: EngineInterface, stage: Stage): Promise<void> {
  // From before the look, so that a choice saved during it is not undone by the older value.
  const before = stage.wasBandOff
  let isOff
  try {
    isOff = (await $.store.get(BAND_OFF)) === true
  } catch {
    return
  }
  // Compared with the store and not with the band, so that a choice that could not be saved stays.
  if (before === isOff) return
  stage.wasBandOff = isOff
  if (stage.isBandOff === isOff) return
  stage.isBandOff = isOff
  $.ui.invalidate('ui.render')
}

/** Keeps looking for as long as the module is loaded. */
export function watchBand($: EngineInterface, stage: Stage): void {
  if (stage.isWatchingBand) return
  stage.isWatchingBand = true
  $.clock.every(LOOK, () => void readBand($, stage))
}

/** Hides or shows the band, here at once and in other sessions when they look. Says what happened. */
export async function toggleBand($: EngineInterface, stage: Stage): Promise<string> {
  const isOff = (stage.isBandOff = !stage.isBandOff)
  $.ui.invalidate('ui.render')
  const text = isOff ? 'Buddy is hidden above the prompt.' : 'Buddy is shown above the prompt.'
  try {
    await $.store.set(BAND_OFF, isOff)
  } catch {
    return `${text} This could not be saved for other sessions.`
  }
  stage.wasBandOff = isOff
  return text
}
