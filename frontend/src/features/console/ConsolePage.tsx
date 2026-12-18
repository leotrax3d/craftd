import { useCallback, useEffect, useRef, useState } from 'react'
import { ArrowDown, ArrowLeft, Send } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import type { ConsoleServerMessage } from '@/api/types/ConsoleServerMessage'
import type { ServerStatus } from '@/api/types/ServerStatus'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import { CommandHistory, sanitizeLine } from './text'
import { useConsoleSocket } from './useConsoleSocket'

const RUNNING: readonly ServerStatus[] = ['running', 'sleeping', 'starting', 'restarting']
const COMMAND_MAX_LENGTH = 1000
const RED = '\x1b[31m'
const YELLOW = '\x1b[33m'
const DIM = '\x1b[2m'
const RESET = '\x1b[0m'

const THEME = {
  background: '#0a0a0a',
  foreground: '#e5e5e5',
  cursor: '#0a0a0a',
  selectionBackground: '#44444488',
}

export default function ConsolePage() {
  const { id = '' } = useParams()
  return <Console key={id} id={id} />
}

function Console({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const server = servers.data?.find((s) => s.id === id)
  const status: ServerStatus | undefined =
    live.data?.find((l) => l.id === id)?.status ?? server?.status

  const termHost = useRef<HTMLDivElement>(null)
  const term = useRef<Terminal | null>(null)
  const [atBottom, setAtBottom] = useState(true)
  const [command, setCommand] = useState('')
  const history = useRef(new CommandHistory())

  const writeLine = useCallback((text: string) => {
    for (const line of text.split('\n')) term.current?.writeln(sanitizeLine(line))
  }, [])

  const onMessage = useCallback(
    (msg: ConsoleServerMessage) => {
      switch (msg.type) {
        case 'log':
          for (const line of msg.lines) term.current?.writeln(sanitizeLine(line))
          break
        case 'output':
          if (msg.text) writeLine(msg.text)
          if (msg.truncated) writeLine(`${YELLOW}${t('console.truncated')}${RESET}`)
          break
        case 'notice':
          writeLine(`${YELLOW}${t(`console.notices.${msg.code}`)}${RESET}`)
          break
        case 'error':
          writeLine(`${RED}${t(`console.errors.${msg.code}`)}${RESET}`)
          break
        case 'ready':
        case 'end':
          break
      }
    },
    [t, writeLine],
  )
  const onReset = useCallback(() => term.current?.reset(), [])
  const { state, canSend, endReason, send, reconnect } = useConsoleSocket(id, {
    onReset,
    onMessage,
  })

  // Terminal lifecycle: created once, fitted to its container.
  useEffect(() => {
    const host = termHost.current
    if (!host) return
    const terminal = new Terminal({
      convertEol: true,
      disableStdin: true,
      cursorBlink: false,
      scrollback: 5000,
      fontSize: 13,
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
      theme: THEME,
    })
    const fit = new FitAddon()
    terminal.loadAddon(fit)
    terminal.open(host)
    fit.fit()
    term.current = terminal
    const updateBottom = () => {
      const b = terminal.buffer.active
      setAtBottom(b.viewportY >= b.baseY)
    }
    const scroll = terminal.onScroll(updateBottom)
    const write = terminal.onWriteParsed(updateBottom)
    const observer = new ResizeObserver(() => fit.fit())
    observer.observe(host)
    return () => {
      observer.disconnect()
      scroll.dispose()
      write.dispose()
      terminal.dispose()
      term.current = null
    }
  }, [])

  // The stream ended because the server stopped: connect again once it runs.
  const wasRunning = useRef(false)
  const isRunning = status !== undefined && RUNNING.includes(status)
  useEffect(() => {
    if (isRunning && !wasRunning.current && state === 'ended' && endReason === 'stopped') {
      reconnect()
    }
    wasRunning.current = isRunning
  }, [isRunning, state, endReason, reconnect])

  const submit = () => {
    const text = command.trim()
    if (!text || !canSend) return
    if (send(text)) {
      history.current.push(text)
      writeLine(`${DIM}> ${text}${RESET}`)
      setCommand('')
    } else {
      writeLine(`${RED}${t('console.errors.notConnected')}${RESET}`)
    }
  }

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'ArrowUp') {
      const prev = history.current.previous(command)
      if (prev !== undefined) setCommand(prev)
      e.preventDefault()
    } else if (e.key === 'ArrowDown') {
      const next = history.current.next()
      if (next !== undefined) setCommand(next)
      e.preventDefault()
    }
  }

  const notFound = servers.isSuccess && !server
  const endedKey = endReason === 'failed' ? 'failed' : endReason
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to="/servers" />} aria-label={t('console.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('console.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
        <Badge variant={state === 'open' ? 'secondary' : 'outline'} aria-live="polite">
          {t(`console.state.${state}`)}
        </Badge>
      </div>

      {servers.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, servers.error)}</AlertDescription>
        </Alert>
      )}
      {notFound && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{t('errors.server_not_found')}</AlertDescription>
        </Alert>
      )}
      {state === 'ended' && endedKey && (
        <Alert role="status">
          <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
            {t(`console.ended.${endedKey}`)}
            {endReason !== 'revoked' && (
              <Button size="sm" variant="outline" onClick={reconnect}>
                {t('console.reconnect')}
              </Button>
            )}
          </AlertDescription>
        </Alert>
      )}
      {state === 'open' && !canSend && (
        <Alert role="status">
          <AlertDescription>{t('console.readOnly')}</AlertDescription>
        </Alert>
      )}

      <div className="relative">
        <div
          ref={termHost}
          role="log"
          aria-label={t('console.logLabel')}
          className="h-[60vh] min-h-64 overflow-hidden rounded-lg border bg-[#0a0a0a] p-2"
        />
        {!atBottom && (
          <Button
            size="sm"
            variant="secondary"
            className="absolute right-4 bottom-3"
            onClick={() => {
              term.current?.scrollToBottom()
              setAtBottom(true)
            }}
          >
            <ArrowDown />
            {t('console.scrollToBottom')}
          </Button>
        )}
      </div>

      {canSend && (
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            submit()
          }}
        >
          <Input
            value={command}
            onChange={(e) => setCommand(e.target.value)}
            onKeyDown={onKeyDown}
            maxLength={COMMAND_MAX_LENGTH}
            disabled={state !== 'open'}
            placeholder={t('console.placeholder')}
            aria-label={t('console.inputLabel')}
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            className="font-mono"
          />
          <Button type="submit" disabled={state !== 'open' || command.trim() === ''}>
            <Send />
            {t('console.send')}
          </Button>
        </form>
      )}
      {canSend && status === 'sleeping' && (
        <p className="text-sm text-muted-foreground">{t('console.sleepingHint')}</p>
      )}
    </div>
  )
}
