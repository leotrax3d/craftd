import type { CrashRequest } from '@/api/types/CrashRequest'
import { CRASH_ATTEMPTS_MAX, CRASH_WINDOW_MAX_MIN } from './schedule'

function parse(text: string, max: number): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null
  const n = Number(text)
  return n >= 1 && n <= max ? n : null
}

/** Validates the crash form like the backend; `null` if a number is out of range. */
export function parseCrashPolicy(enabled: boolean, attempts: string, window: string): CrashRequest | null {
  const max_attempts = parse(attempts, CRASH_ATTEMPTS_MAX)
  const window_min = parse(window, CRASH_WINDOW_MAX_MIN)
  if (max_attempts === null || window_min === null) return null
  return { enabled, max_attempts, window_min }
}
