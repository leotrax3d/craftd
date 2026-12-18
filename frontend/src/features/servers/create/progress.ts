import type { ServerStatus } from '@/api/types/ServerStatus'

export type StepState = 'pending' | 'active' | 'done' | 'failed'

export interface CreationProgress {
  image: StepState
  /** `null`: no first start is expected. */
  start: StepState | null
}

/** How long after the wizard the first start is still expected. */
export const START_WINDOW_MS = 60_000

/**
 * What the server page shows right after the wizard: pulling the image and
 * setting up the container, then the first start. `null` once there is
 * nothing to tell.
 */
export function creationProgress(
  status: ServerStatus,
  onboarding: { autostart: boolean; at: number } | undefined,
  now: number,
): CreationProgress | null {
  const expectStart = !!onboarding?.autostart && now - onboarding.at < START_WINDOW_MS
  switch (status) {
    case 'creating':
      return { image: 'active', start: onboarding?.autostart ? 'pending' : null }
    case 'failed':
      return { image: 'failed', start: null }
    case 'stopped':
      return expectStart ? { image: 'done', start: 'active' } : null
    case 'starting':
      return onboarding ? { image: 'done', start: 'active' } : null
    case 'running':
    case 'sleeping':
      return onboarding && expectStart ? { image: 'done', start: 'done' } : null
    default:
      return null
  }
}
