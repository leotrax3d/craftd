import type { ErrorResponse } from './types/ErrorResponse'

/** Error returned by the craftd API (`{ error: { code, message } }`). */
export class ApiError extends Error {
  readonly status: number
  readonly code: string
  /** Seconds from the `Retry-After` header, if present. */
  readonly retryAfter?: number

  constructor(status: number, code: string, message: string, retryAfter?: number) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
    this.retryAfter = retryAfter
  }
}

function isErrorResponse(value: unknown): value is ErrorResponse {
  if (typeof value !== 'object' || value === null || !('error' in value)) return false
  const error = (value as { error: unknown }).error
  return typeof error === 'object' && error !== null && 'code' in error
}

/** JSON request (or, with `blob`, a raw body) against the same-origin API; the session cookie is sent automatically. */
export async function apiFetch<T>(
  path: string,
  options: { method?: string; body?: unknown; blob?: Blob } = {},
): Promise<T> {
  const { blob } = options
  const res = await fetch(path, {
    method: options.method ?? 'GET',
    credentials: 'same-origin',
    headers: blob
      ? { 'Content-Type': blob.type || 'application/octet-stream' }
      : options.body === undefined
        ? undefined
        : { 'Content-Type': 'application/json' },
    body: blob ?? (options.body === undefined ? undefined : JSON.stringify(options.body)),
  })
  if (res.status === 204) return undefined as T
  const data: unknown = await res.json().catch(() => null)
  if (!res.ok) {
    const retry = Number(res.headers.get('Retry-After'))
    const retryAfter = Number.isFinite(retry) && retry > 0 ? retry : undefined
    if (isErrorResponse(data)) {
      throw new ApiError(res.status, data.error.code, data.error.message, retryAfter)
    }
    throw new ApiError(res.status, 'unknown', res.statusText, retryAfter)
  }
  return data as T
}
