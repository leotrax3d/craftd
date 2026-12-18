import { useCallback, useEffect, useRef, useState } from 'react'
import type { ConsoleClientMessage } from '@/api/types/ConsoleClientMessage'
import type { ConsoleEnd } from '@/api/types/ConsoleEnd'
import type { ConsoleServerMessage } from '@/api/types/ConsoleServerMessage'

export type ConnectionState = 'connecting' | 'open' | 'reconnecting' | 'ended'
/** Why the connection will not be retried on its own. */
export type EndReason = ConsoleEnd | 'failed'

const BACKOFF_START_MS = 1000
const BACKOFF_MAX_MS = 30_000
/** Consecutive failed attempts (never opened) before giving up. */
const MAX_FAILURES = 8

export interface ConsoleHandlers {
  /** A new connection is ready: the history is about to be replayed. */
  onReset: () => void
  onMessage: (msg: ConsoleServerMessage) => void
}

function parse(data: unknown): ConsoleServerMessage | null {
  if (typeof data !== 'string') return null
  try {
    const value: unknown = JSON.parse(data)
    if (typeof value === 'object' && value !== null && 'type' in value) {
      return value as ConsoleServerMessage
    }
  } catch {
    // Ignore malformed frames.
  }
  return null
}

function consoleUrl(serverId: string): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${location.host}/api/v1/ws/servers/${encodeURIComponent(serverId)}/console`
}

/**
 * Console WebSocket of one server with automatic reconnects (exponential
 * backoff). After the server ended the stream (container stopped) or
 * several attempts failed, it stays closed until `reconnect` is called. The
 * hook starts in `connecting`, so give it a `key` per server.
 */
export function useConsoleSocket(serverId: string, handlers: ConsoleHandlers) {
  const [state, setState] = useState<ConnectionState>('connecting')
  const [canSend, setCanSend] = useState(false)
  const [endReason, setEndReason] = useState<EndReason | null>(null)
  const [attempt, setAttempt] = useState(0)
  const socket = useRef<WebSocket | null>(null)
  const handlersRef = useRef(handlers)
  useEffect(() => {
    handlersRef.current = handlers
  })

  const reconnect = useCallback(() => {
    setState('connecting')
    setEndReason(null)
    setAttempt((n) => n + 1)
  }, [])

  useEffect(() => {
    let disposed = false
    let ended = false
    let failures = 0
    let delay = BACKOFF_START_MS
    let timer: ReturnType<typeof setTimeout> | undefined

    const connect = () => {
      let opened = false
      const ws = new WebSocket(consoleUrl(serverId))
      socket.current = ws
      ws.onopen = () => {
        opened = true
        failures = 0
        delay = BACKOFF_START_MS
        setState('open')
        setEndReason(null)
      }
      ws.onmessage = (event) => {
        const msg = parse(event.data)
        if (!msg) return
        if (msg.type === 'ready') {
          setCanSend(msg.can_send)
          handlersRef.current.onReset()
        } else if (msg.type === 'end') {
          ended = true
          setEndReason(msg.reason)
          setState('ended')
        }
        handlersRef.current.onMessage(msg)
      }
      ws.onclose = () => {
        if (disposed || socket.current !== ws) return
        socket.current = null
        if (ended) return
        if (!opened) failures += 1
        if (failures >= MAX_FAILURES) {
          setEndReason('failed')
          setState('ended')
          return
        }
        setState('reconnecting')
        const jitter = Math.random() * 0.3 * delay
        timer = setTimeout(connect, delay + jitter)
        delay = Math.min(delay * 2, BACKOFF_MAX_MS)
      }
    }

    connect()
    return () => {
      disposed = true
      clearTimeout(timer)
      socket.current?.close()
      socket.current = null
    }
  }, [serverId, attempt])

  /** Sends a command; `false` if the connection is not open. */
  const send = useCallback((command: string): boolean => {
    const ws = socket.current
    if (ws?.readyState !== WebSocket.OPEN) return false
    const msg: ConsoleClientMessage = { type: 'command', command }
    ws.send(JSON.stringify(msg))
    return true
  }, [])

  return { state, canSend, endReason, send, reconnect }
}
