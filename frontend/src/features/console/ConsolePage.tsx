import { groups, group, type Group } from './filter'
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
  const status: ServerStatus | undefined = live.data?.find((l) => l.id === id)?.status ?? server?.status

  const termHost = useRef<HTMLDivElement>(null)
  const term = useRef<Terminal | null>(null)
  const [atBottom, setAtBottom] = useState(true)
  const [command, setCommand] = useState('')
  const history = useRef(new CommandHistory())

  const storage = 'console-filter-' + id
  const [hidden, setHidden] = useState(() => (localStorage.getItem(storage) ?? 'rcon').split(',').filter(Boolean))
  const [search, setSearch] = useState('')
  const [reverse, setReverse] = useState(false)
  const buffer = useRef<{ text: string; plain: string; kind: Group }[]>([])
  const options = useRef({ hidden, search, reverse })
  const frame = useRef<number | null>(null)
  const redraw = useCallback(() => {
    if (frame.current !== null) return
    frame.current = requestAnimationFrame(() => {
      frame.current = null
      const f = options.current
      const lines = buffer.current.filter((l) => !f.hidden.includes(l.kind) && l.plain.includes(f.search.toLowerCase()))
      if (f.reverse) lines.reverse()
      term.current?.write('\x1bc' + lines.map((l) => l.text).join('\r\n'), () => {
        if (f.reverse) term.current?.scrollToTop()
      })
    })
  }, [])
  useEffect(() => {
    options.current = { hidden, search, reverse }
    localStorage.setItem(storage, hidden.join(','))
    redraw()
    return () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current)
      frame.current = null
    }
  }, [storage, hidden, search, reverse, redraw])
  const writeLine = useCallback(
    (raw: string, log = false) => {
      const f = options.current
      for (const line of raw.split('\n')) {
        const text = sanitizeLine(line)
        const plain = text.replace(new RegExp(String.fromCharCode(27) + '\\[[0-9;]*m', 'g'), '')
        const kind = log ? group(plain) : 'command'
        buffer.current.push({ text, plain: plain.toLowerCase(), kind })
        if (buffer.current.length > 5000) buffer.current.shift()
        if (f.reverse) redraw()
        else if (!f.hidden.includes(kind) && plain.toLowerCase().includes(f.search.toLowerCase()))
          term.current?.writeln(text)
      }
    },
    [redraw],
  )

  const onMessage = useCallback(
    (msg: ConsoleServerMessage) => {
      switch (msg.type) {
        case 'log':
          for (const line of msg.lines) writeLine(line, true)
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
  const onReset = useCallback(() => {
    buffer.current = []
    term.current?.reset()
  }, [])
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
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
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

      <div className="flex flex-wrap items-center gap-2">
        <Input
          type="search"
          className="min-w-36 flex-1"
          aria-label={t('logs.search')}
          placeholder={t('logs.search')}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <Button size="sm" variant="outline" onClick={() => setReverse(!reverse)}>
          {t(reverse ? 'logs.new' : 'logs.old')}
        </Button>
        <div className="flex w-full flex-wrap gap-1">
          {groups.map((key) => (
            <Button
              key={key}
              size="sm"
              variant={hidden.includes(key) ? 'outline' : 'secondary'}
              className={hidden.includes(key) ? 'opacity-50 line-through' : ''}
              aria-pressed={!hidden.includes(key)}
              onClick={() => setHidden(hidden.includes(key) ? hidden.filter((k) => k !== key) : [...hidden, key])}
            >
              {t('logs.' + key)}
            </Button>
          ))}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setSearch('')
              setHidden([])
              setReverse(false)
            }}
          >
            {t('logs.all')}
          </Button>
        </div>
      </div>
      <div className="relative">
        <div
          ref={termHost}
          role="log"
          aria-label={t('console.logLabel')}
          className="h-[clamp(12rem,calc(100dvh-24rem),60dvh)] sm:h-[clamp(14rem,calc(100dvh-20rem),60dvh)] overflow-hidden rounded-lg border bg-[#0a0a0a] p-2"
        />
        {!reverse && !atBottom && (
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
          className="sticky bottom-0 z-10 flex gap-2 bg-background py-1"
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
    </div>
  )
}
