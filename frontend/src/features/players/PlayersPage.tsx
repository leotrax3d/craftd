import { DisciplineDialog } from './DisciplineDialog'
import { Inventory } from './Inventory'
import { useState, type FormEvent, type ReactNode } from 'react'
import { ArrowLeft, DoorOpen, ListMinus, ListPlus, Shield, ShieldOff, Trash2, UserPlus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import type { PlayerList } from '@/api/types/PlayerList'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import { useAddPlayer, useKickPlayer, usePlayers, useRemovePlayer } from './api'
import { hasName, suggestNames } from './names'
import { onlineEmptyMessage } from './online'
import { avatarUrl, isValidPlayerName, isValidReason, REASON_MAX } from './validation'

export default function PlayersPage() {
  const { id = '' } = useParams()
  return <Players key={id} id={id} />
}

interface Row {
  name: string
  uuid?: string | null
  detail?: string | null
  /** Shown next to the name, e.g. the OP badge. */
  badge?: string | null
}

function Players({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const players = usePlayers(id)
  const add = useAddPlayer(id)
  const remove = useRemovePlayer(id)
  const kick = useKickPlayer(id)
  const [offlineName, setOfflineName] = useState('')

  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status
  const view = players.data
  const method = view?.method ?? null
  const error = players.error ?? add.error ?? remove.error ?? kick.error
  const opNames = (view?.ops ?? []).map((o) => o.name)
  const whitelisted = (view?.whitelist ?? []).map((w) => w.name)
  const suggestions = suggestNames(view?.online ?? null, view?.recent ?? [], [])
  const toggleOp = (name: string, isOp: boolean) =>
    isOp ? remove.mutate({ list: 'ops', name }) : add.mutate({ list: 'ops', name })
  const toggleWhitelist = (name: string) =>
    hasName(whitelisted, name) ? remove.mutate({ list: 'whitelist', name }) : add.mutate({ list: 'whitelist', name })
  const busy = add.isPending || remove.isPending || kick.isPending

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('players.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
        {view && (status === 'running' || status === 'stopped') &&
          <DisciplineDialog id={id} running={status === 'running'} />}
      </div>

      {error && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, error)}</AlertDescription>
        </Alert>
      )}
      {view && method !== 'rcon' && (
        <p className="text-sm text-muted-foreground">
          {method === 'files' && t(view.status === 'sleeping' ? 'players.method.sleeping' : 'players.method.files')}
          {method === null && t('players.method.busy')}
        </p>
      )}
      {players.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}

      {view && (
        <div className="grid gap-4 lg:grid-cols-2">
          <Section
            title={t('players.online.title')}
            empty={(() => {
              const m = onlineEmptyMessage(view.online_source, view.online_count)
              return t(m.key, m.values ?? {})
            })()}
            rows={(view.online ?? []).map((name) => ({
              name,
              badge: hasName(opNames, name) ? t('players.op') : null,
            }))}
            action={
              method === 'rcon'
                ? (row) => (
                    <div className="flex items-center">
                      <Inventory id={id} name={row.name} editable={server?.permissions.includes("console") ?? false} />
                      <OpButton name={row.name} isOp={hasName(opNames, row.name)} disabled={busy} onToggle={toggleOp} />
                      <Button
                        variant="ghost"
                        size="icon"
                        disabled={busy}
                        title={t(hasName(whitelisted, row.name) ? 'players.unwhitelist' : 'players.whitelistAdd')}
                        aria-label={t(hasName(whitelisted, row.name) ? 'players.unwhitelist' : 'players.whitelistAdd')}
                        onClick={() => toggleWhitelist(row.name)}
                      >
                        {hasName(whitelisted, row.name) ? <ListMinus /> : <ListPlus />}
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon"
                        disabled={busy}
                        title={t('players.kick')}
                        aria-label={t('players.kick')}
                        onClick={() => kick.mutate({ name: row.name })}
                      >
                        <DoorOpen />
                      </Button>
                    </div>
                  )
                : undefined
            }
          />
          <Section
            title={t('tools.recent')}
            empty={t('inventory.noRecent')}
            rows={view.recent.filter(name => !hasName(view.online ?? [], name)).map(name => ({ name }))}
            action={row => <Inventory offline ready={status === 'stopped'} id={id} name={row.name}
              editable={server?.permissions.includes('console') ?? false} />}
          >
            {status === 'stopped' && <div className="flex items-end gap-2">
              <label className="grid flex-1 gap-1 text-sm">
                {t('inventory.offlinePlayer')}
                <Input value={offlineName} onChange={event => setOfflineName(event.target.value)} />
              </label>
              {isValidPlayerName(offlineName.trim()) && <Inventory key={offlineName} offline ready id={id}
                name={offlineName.trim()} editable={server?.permissions.includes('console') ?? false} />}
            </div>}
          </Section>
          <ListSection
            list="whitelist"
            rows={view.whitelist.map((w) => ({ ...w, badge: hasName(opNames, w.name) ? t('players.op') : null }))}
            suggestions={suggestions}
            extra={(row) => (
              <OpButton name={row.name} isOp={hasName(opNames, row.name)} disabled={busy || method === null} onToggle={toggleOp} />
            )}
            method={method}
            busy={busy}
            onAdd={(name) => add.mutate({ list: 'whitelist', name })}
            onRemove={(name) => remove.mutate({ list: 'whitelist', name })}
          />
          <ListSection
            list="ops"
            suggestions={suggestions}
            rows={view.ops.map((o) => ({ ...o, detail: o.level != null ? t('players.level', { level: o.level }) : null }))}
            method={method}
            busy={busy}
            onAdd={(name) => add.mutate({ list: 'ops', name })}
            onRemove={(name) => remove.mutate({ list: 'ops', name })}
          />
          <ListSection
            list="bans"
            suggestions={suggestions}
            rows={view.bans.map(b => ({
              ...b,
              detail: [b.reason, b.expires && b.expires !== 'forever' && t('discipline.expires', { date: b.expires })]
                .filter(Boolean).join(' · '),
            }))}
            method={method}
            busy={busy}
            withReason
            onAdd={(name, reason) => add.mutate({ list: 'bans', name, reason })}
            onRemove={(name) => remove.mutate({ list: 'bans', name })}
          />
          {view.ip_bans.length > 0 && (
            <Section
              title={t('players.ipBans.title')}
              empty=""
              rows={view.ip_bans.map((b) => ({ name: b.ip, detail: b.reason }))}
              noAvatar
            />
          )}
        </div>
      )}
    </div>
  )
}

function Section(props: {
  title: string
  empty: string
  rows: Row[]
  noAvatar?: boolean
  action?: (row: Row) => ReactNode
  children?: ReactNode
}) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{props.title}</CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        {props.children}
        {props.rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">{props.empty}</p>
        ) : (
          <ul className="flex flex-col divide-y">
            {props.rows.map((row) => {
              const src = props.noAvatar ? null : avatarUrl(row)
              return (
                <li key={`${row.uuid ?? ''}${row.name}`} className="flex items-center gap-3 py-2">
                  {src && (
                    <img
                      src={src}
                      alt=""
                      width={32}
                      height={32}
                      loading="lazy"
                      referrerPolicy="no-referrer"
                      className="size-8 rounded-sm bg-muted"
                    />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="truncate font-medium">{row.name}</span>
                      {row.badge && <Badge variant="secondary">{row.badge}</Badge>}
                    </div>
                    {row.detail && <div className="truncate text-xs text-muted-foreground">{row.detail}</div>}
                  </div>
                  {props.action?.(row)}
                </li>
              )
            })}
          </ul>
        )}
      </CardContent>
    </Card>
  )
}

function ListSection(props: {
  list: PlayerList
  rows: Row[]
  method: 'rcon' | 'files' | null
  busy: boolean
  withReason?: boolean
  /** Names offered while typing (online and recently seen players). */
  suggestions: string[]
  /** Extra per-row action next to the remove button. */
  extra?: (row: Row) => ReactNode
  onAdd: (name: string, reason?: string) => void
  onRemove: (name: string) => void
}) {
  const { t } = useTranslation()
  const [name, setName] = useState('')
  const [reason, setReason] = useState('')
  const trimmed = name.trim()
  const valid = isValidPlayerName(trimmed) && isValidReason(reason)
  const disabled = props.method === null
  const listId = `players-${props.list}-names`

  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!valid || disabled) return
    props.onAdd(trimmed, props.withReason ? reason.trim() : undefined)
    setName('')
    setReason('')
  }

  return (
    <Section
      title={t(`players.${props.list}.title`)}
      empty={t(`players.${props.list}.empty`)}
      rows={props.rows}
      action={(row) => (
        <div className="flex items-center">
          {props.extra?.(row)}
          <Button
            variant="ghost"
            size="icon"
            disabled={props.busy || disabled}
            aria-label={t('players.remove', { name: row.name })}
            onClick={() => props.onRemove(row.name)}
          >
            <Trash2 />
          </Button>
        </div>
      )}
    >
      <form onSubmit={submit} className="flex flex-wrap gap-2">
        <Input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={t('players.namePlaceholder')}
          aria-label={t('players.name')}
          maxLength={16}
          autoComplete="off"
          list={listId}
          className="min-w-32 flex-1"
          disabled={disabled}
        />
        <datalist id={listId}>
          {props.suggestions
            .filter((n) => !hasName(props.rows.map((r) => r.name), n))
            .map((n) => (
              <option key={n} value={n} />
            ))}
        </datalist>
        {props.withReason && (
          <Input
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            placeholder={t('players.reasonPlaceholder')}
            aria-label={t('players.reason')}
            maxLength={REASON_MAX}
            autoComplete="off"
            className="min-w-32 flex-1"
            disabled={disabled}
          />
        )}
        <Button type="submit" variant="outline" disabled={!valid || props.busy || disabled}>
          <UserPlus />
          {t('players.add')}
        </Button>
      </form>
      {trimmed !== '' && !isValidPlayerName(trimmed) && (
        <p className="text-xs text-destructive">{t('errors.invalid_player_name')}</p>
      )}
    </Section>
  )
}

function OpButton(props: {
  name: string
  isOp: boolean
  disabled: boolean
  onToggle: (name: string, isOp: boolean) => void
}) {
  const { t } = useTranslation()
  const label = t(props.isOp ? 'players.removeOp' : 'players.makeOp')
  return (
    <Button
      variant="ghost"
      size="icon"
      disabled={props.disabled}
      title={label}
      aria-label={`${label}: ${props.name}`}
      onClick={() => props.onToggle(props.name, props.isOp)}
    >
      {props.isOp ? <ShieldOff /> : <Shield />}
    </Button>
  )
}
