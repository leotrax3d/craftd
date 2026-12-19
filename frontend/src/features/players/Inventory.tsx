import { StackIcon } from './StackIcon'
import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Backpack, RefreshCw } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Dialog, DialogContent, DialogTitle, DialogDescription } from '@/components/ui/dialog'
import { errorMessage } from '@/features/auth/errors'
import { NumberField } from '../servers/NumberField'

interface Stack {
  slot: number
  count: number
  item: string
  revision: string
  custom: boolean
}
interface Props {
  id: string
  name: string
  editable: boolean
  offline?: boolean
  ready?: boolean
}

export function Inventory(props: Props) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const title = t(props.offline ? 'tools.profile' : 'inventory.title', { name: props.name })
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Button variant="ghost" size="icon" title={title} aria-label={title} onClick={() => setOpen(true)}>
        <Backpack />
      </Button>
      <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-2xl">
        <DialogTitle>{title}</DialogTitle>
        <DialogDescription>{t('tools.profileHint')}</DialogDescription>
        {open && <Profile {...props} />}
      </DialogContent>
    </Dialog>
  )
}

function Profile(props: Props) {
  const { t } = useTranslation()
  const [ender, setEnder] = useState(false)
  const profile = useQuery({
    queryKey: ['profile', props.id, props.name],
    queryFn: () =>
      apiFetch<{ seconds: number | null; deaths: number | null; mobKills: number | null; playerKills: number | null; walkedMeters: number | null; jumps: number | null }>(
        `/api/v1/servers/${props.id}/profile/${encodeURIComponent(props.name)}`,
      ),
  })
  const counters = ['mobKills', 'playerKills', 'walkedMeters', 'jumps'] as const
  const seconds = profile.data?.seconds
  return (
    <>
      {profile.error && <p role="alert">{errorMessage(t, profile.error)}</p>}
      <div className="flex flex-wrap gap-4 text-sm">
        <span>
          {t('tools.play')} ·{' '}
          {seconds == null ? '—' : Math.floor(seconds / 3600) + ' h ' + Math.floor((seconds % 3600) / 60) + ' min'}
        </span>
        <span>
          {t('tools.deaths')} · {profile.data?.deaths ?? '—'}
        </span>
        {counters.map(key => <span key={key}>{t('liveGameplay.' + key)} · {profile.data?.[key]?.toLocaleString() ?? '—'}</span>)}
      </div>
      {props.offline && !props.ready && <p className="text-sm text-muted-foreground">{t('inventory.offlineStop')}</p>}
      {(!props.offline || props.ready) && (
        <>
          <div className="flex gap-2">
            <Button size="sm" variant={ender ? 'outline' : 'secondary'} onClick={() => setEnder(false)}>
              {t('inventory.bag')}
            </Button>
            <Button size="sm" variant={ender ? 'secondary' : 'outline'} onClick={() => setEnder(true)}>
              {t('tools.ender')}
            </Button>
          </div>
          {!ender && (
            <p className="text-xs text-muted-foreground">
              {t(props.editable ? 'inventory.hint' : 'inventory.readOnly')}
            </p>
          )}
          <Contents key={String(ender)} {...props} editable={(!ender || !!props.offline) && props.editable} ender={ender} />
        </>
      )}
    </>
  )
}

function Contents({ id, name, editable, ender, offline }: Props & { ender: boolean }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const view = offline ? 'offline-inventory' : ender ? 'ender' : 'inventory'
  const path = `/api/v1/servers/${id}/${view}/${encodeURIComponent(name)}` + (offline ? `?ender=${ender}` : '')
  const queryKey = ['inventory', id, name, view, ender]
  const groups = ender ? [[0, 27]] : offline ? [[9, 27], [0, 9], [100, 4], [150, 1]] : [[9, 27], [0, 9]]
  const slotLabel = (n: number) => n === 150 ? t('inventory.offhand')
    : n >= 100 ? t('inventory.armorSlot', { n: n - 99 }) : t('inventory.slot', { n: n + 1 })
  const query = useQuery({
    queryKey,
    queryFn: () => apiFetch<Stack[]>(path),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })
  const [slot, setSlot] = useState(0)
  const current = query.data?.find((s) => s.slot === slot)
  const save = useMutation({
    mutationFn: (body: { item: string | null; count: number }) =>
      apiFetch<Stack[]>(path, { method: 'POST', body: { ...body, slot, expected: current?.revision ?? null } }),
    onSuccess: (data) => cache.setQueryData(queryKey, data),
  })
  const error = query.error ?? save.error
  const busy = save.isPending || query.isFetching
  return (
    <div className="min-w-0 space-y-3">
      <div className="flex items-center justify-between">
        <span className="font-medium">{t(ender ? 'tools.enderRead' : 'inventory.bag')}</span>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => {
            save.reset()
            void query.refetch()
          }}
        >
          <RefreshCw /> {t('inventory.refresh')}
        </Button>
      </div>
      {query.isPending && <p>{t('auth.loading')}</p>}
      {query.data && (
        <>
          {groups.map(([start, length]) => (
            <div key={start}>
              {!ender && start === 0 && <p className="mb-2 font-medium">{t('inventory.hotbar')}</p>}
              {start === 100 && <p className="mb-2 font-medium">{t('inventory.armor')}</p>}
              {start === 150 && <p className="mb-2 font-medium">{t('inventory.offhand')}</p>}
              <div className="grid grid-cols-9 gap-1">
                {Array.from({ length }, (_, i) => {
                  const n = start + i
                  const stack = query.data.find((s) => s.slot === n)
                  const title =
                    slotLabel(n) +
                    ' · ' +
                    (stack ? stack.item + ' × ' + stack.count : t('inventory.empty'))
                  return (
                    <button
                      key={n}
                      title={title}
                      aria-label={title}
                      aria-pressed={slot === n}
                      disabled={busy}
                      onClick={() => {
                        setSlot(n)
                        save.reset()
                      }}
                      className="relative grid aspect-square min-w-0 place-items-center rounded-md border bg-muted/40 text-[10px] aria-pressed:border-primary aria-pressed:bg-primary/15 sm:text-xs"
                    >
                      {stack ? (
                        <>
                          <StackIcon item={stack.item} />
                          <strong className="absolute right-0 bottom-0 rounded bg-background/90 px-0.5 leading-tight">
                            {stack.count}
                          </strong>
                        </>
                      ) : (
                        <span className="text-muted-foreground">{n >= 100 ? '—' : n + 1}</span>
                      )}
                    </button>
                  )
                })}
              </div>
            </div>
          ))}
          <p className="break-all font-medium">
            {slotLabel(slot)} ·{' '}
            {current ? current.item + ' × ' + current.count : t('inventory.empty')}
          </p>
          {editable && (
            <Editor
              key={slot + '-' + query.dataUpdatedAt}
              current={current}
              disabled={busy || !!query.error}
              apply={(item, count) => save.mutate({ item, count })}
            />
          )}
        </>
      )}
      {error && (
        <p role="alert" className="text-destructive">
          {errorMessage(t, error)}
        </p>
      )}
      {save.isSuccess && <p role="status">{t('inventory.saved')}</p>}
    </div>
  )
}

function Editor({
  current,
  disabled,
  apply,
}: {
  current?: Stack
  disabled: boolean
  apply: (item: string | null, count: number) => void
}) {
  const { t } = useTranslation()
  const [item, setItem] = useState(current?.item ?? '')
  const [count, setCount] = useState(String(current?.count ?? 1))
  const [confirm, setConfirm] = useState<'clear' | 'replace' | null>(null)
  const full = item.includes(':') ? item : 'minecraft:' + item
  const valid =
    /^[a-z0-9_.-]+:[a-z0-9_./-]+$/.test(full) &&
    full !== 'minecraft:air' &&
    /^\d+$/.test(count) &&
    Number(count) >= 1 &&
    Number(count) <= 64
  return (
    <fieldset disabled={disabled} className="space-y-3">
      <div className="grid grid-cols-[minmax(0,1fr)_6rem] items-end gap-2">
        <label className="grid gap-2">
          {t('inventory.item')}
          <Input
            className="h-10"
            placeholder="minecraft:stone"
            value={item}
            maxLength={160}
            onChange={(e) => {
              setItem(e.target.value)
              setConfirm(null)
            }}
          />
        </label>
        <NumberField
          id="stack-count"
          label={t('inventory.count')}
          min={1}
          max={64}
          step={1}
          value={count}
          onChange={(v) => {
            setCount(v)
            setConfirm(null)
          }}
        />
      </div>
      {current?.custom && <p className="text-amber-500">{t('inventory.custom')}</p>}
      {confirm ? (
        <>
          <p>
            {t(confirm === 'clear' ? 'inventory.clearPrompt' : 'inventory.replacePrompt', {
              item: full,
              count: Number(count),
            })}
          </p>
          <div className="flex gap-2">
            <Button variant="outline" onClick={() => setConfirm(null)}>
              {t('inventory.cancel')}
            </Button>
            <Button
              variant="destructive"
              onClick={() => {
                setConfirm(null)
                if (confirm === 'clear') apply(null, 0)
                else apply(full, Number(count))
              }}
            >
              {t('inventory.confirm')}
            </Button>
          </div>
        </>
      ) : (
        <div className="flex gap-2">
          <Button
            disabled={!valid || (current?.item === full && current.count === Number(count))}
            onClick={() => (current ? setConfirm('replace') : apply(full, Number(count)))}
          >
            {t('serverSettings.save')}
          </Button>
          {current && (
            <Button variant="outline" onClick={() => setConfirm('clear')}>
              {t('inventory.clear')}
            </Button>
          )}
        </div>
      )}
    </fieldset>
  )
}
