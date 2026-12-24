import type { EngineInterface } from 'claude-code'

/** The shape of the IDs of sessions and of Buddy's events. */
export const ID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/

/** The ID that the hook gets as `session_id`, also after `/clear`, or `null` if it has another shape. */
export async function sessionId($: EngineInterface): Promise<string | null> {
  const id = await $.session.id().catch(() => '')
  return ID.test(id) ? id : null
}
