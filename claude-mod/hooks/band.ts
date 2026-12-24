// Whether the band is hidden, as `/pet-band` leaves it for every session.

import type { EngineInterface } from 'claude-code'

import type { Stage } from './follow'

const BAND_OFF = 'isBandOff'
/** Nothing tells when another session changes the store, so look this often. */
const LOOK = 3000

/** Takes over the stored choice if it changed since the last look. One look at a time, and none during a save. */
export async function readBand($: EngineInterface, stage: Stage): Promise<void> {
  if (stage.isReadingBand || stage.bandSaves > 0) return
  stage.isReadingBand = true
  const { bandToggles } = stage
  let isOff
  try {
    isOff = (await $.store.get(BAND_OFF)) === true
  } catch {
    return
  } finally {
    stage.isReadingBand = false
  }
  // The user has chosen since, so what was read is out of date.
  if (stage.bandToggles !== bandToggles) return
  // Compared with the store and not with the band, so that a choice that could not be saved stays.
  if (stage.wasBandOff === isOff) return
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
  stage.bandToggles++
  $.ui.invalidate('ui.render')
  const text = isOff ? 'Buddy is hidden above the prompt.' : 'Buddy is shown above the prompt.'
  stage.bandSaves++
  try {
    await $.store.set(BAND_OFF, isOff)
    stage.wasBandOff = isOff
  } catch {
    return `${text} This could not be saved for other sessions.`
  } finally {
    stage.bandSaves--
  }
  return text
}
