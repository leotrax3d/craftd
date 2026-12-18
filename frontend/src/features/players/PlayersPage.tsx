import { useState, type FormEvent, type ReactNode } from 'react'
import { ArrowLeft, DoorOpen, Trash2, UserPlus } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import type { PlayerList } from '@/api/types/PlayerList'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import { useAddPlayer, useKickPlayer, usePlayers, useRemovePlayer } from './api'
import { avatarUrl, isValidPlayerName, isValidReason, REASON_MAX } from './validation'

export default function PlayersPage() {
  const { id = '' } = useParams()
  return <Players key={id} id={id} />
}

interface Row {
  name: string
  uuid?: string | null
  detail?: string | null
}

function Players({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const players = usePlayers(id)
  const add = useAddPlayer(id)
  const remove = useRemovePlayer(id)
  const kick = useKickPlayer(id)

  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status
  const view = players.data
  const method = view?.method ?? null
  const error = players.error ?? add.error ?? remove.error ?? kick.error
  const busy = add.isPending || remove.isPending || kick.isPending

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to="/servers" />} aria-label={t('players.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('players.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
      </div>

      {error && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, error)}</AlertDescription>
        </Alert>
      )}
      {view && (
        <p className="text-sm text-muted-foreground">
          {method === 'rcon' && t('players.method.rcon')}
          {method === 'files' && t(view.status === 'sleeping' ? 'players.method.sleeping' : 'players.method.files')}
          {method === null && t('players.method.busy')}
        </p>
      )}
      {players.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}

      {view && (
        <div className="grid gap-4 lg:grid-cols-2">
          <Section
            title={t('players.online.title')}
            description={t('players.online.description')}
            empty={view.online === null ? t('players.online.unavailable') : t('players.online.empty')}
            rows={(view.online ?? []).map((name) => ({ name }))}
            action={
              method === 'rcon'
                ? (row) => (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={busy}
                      onClick={() => kick.mutate({ name: row.name })}
                    >
                      <DoorOpen />
                      {t('players.kick')}
                    </Button>
                  )
                : undefined
            }
          />
          <ListSection
            list="whitelist"
            rows={view.whitelist}
            method={method}
            busy={busy}
            onAdd={(name) => add.mutate({ list: 'whitelist', name })}
            onRemove={(name) => remove.mutate({ list: 'whitelist', name })}
          />
          <ListSection
            list="ops"
            rows={view.ops.map((o) => ({ ...o, detail: o.level != null ? t('players.level', { level: o.level }) : null }))}
            method={method}
            busy={busy}
            onAdd={(name) => add.mutate({ list: 'ops', name })}
            onRemove={(name) => remove.mutate({ list: 'ops', name })}
          />
          <ListSection
            list="bans"
            rows={view.bans.map((b) => ({ ...b, detail: b.reason }))}
            method={method}
            busy={busy}
            withReason
            onAdd={(name, reason) => add.mutate({ list: 'bans', name, reason })}
            onRemove={(name) => remove.mutate({ list: 'bans', name })}
          />
          {view.ip_bans.length > 0 && (
            <Section
              title={t('players.ipBans.title')}
              description={t('players.ipBans.description')}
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
  description: string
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
        <CardDescription>{props.description}</CardDescription>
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
                    <div className="truncate font-medium">{row.name}</div>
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
  onAdd: (name: string, reason?: string) => void
  onRemove: (name: string) => void
}) {
  const { t } = useTranslation()
  const [name, setName] = useState('')
  const [reason, setReason] = useState('')
  const trimmed = name.trim()
  const valid = isValidPlayerName(trimmed) && isValidReason(reason)
  const disabled = props.method === null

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
      description={t(`players.${props.list}.description`)}
      empty={t(`players.${props.list}.empty`)}
      rows={props.rows}
      action={(row) => (
        <Button
          variant="ghost"
          size="icon"
          disabled={props.busy || disabled}
          aria-label={t('players.remove', { name: row.name })}
          onClick={() => props.onRemove(row.name)}
        >
          <Trash2 />
        </Button>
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
          className="min-w-32 flex-1"
          disabled={disabled}
        />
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
