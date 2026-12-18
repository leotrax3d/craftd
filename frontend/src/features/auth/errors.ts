import type { TFunction } from 'i18next'
import { ApiError } from '@/api/client'

/** Translated message for an API or network error. */
export function errorMessage(t: TFunction, error: unknown): string {
  if (error instanceof ApiError) {
    const key = `errors.${error.code}`
    const minutes = Math.max(1, Math.ceil((error.retryAfter ?? 60) / 60))
    return t(key, { minutes, defaultValue: t('errors.unknown') })
  }
  if (error instanceof TypeError) return t('errors.network')
  return t('errors.unknown')
}

/** Mirrors the backend validation in `auth::validate_*`. */
export const USERNAME_PATTERN = /^[A-Za-z0-9_.-]{3,32}$/
export const PASSWORD_MIN = 10
export const PASSWORD_MAX = 256
