import { useMutation, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import { useState, type FormEvent } from 'react'
import { ArrowLeft, Download, Package, RefreshCw, Search, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import type { InstallResult } from '@/api/types/InstallResult'
import type { DependencyCheck } from '@/api/types/DependencyCheck'
import type { InstalledMod } from '@/api/types/InstalledMod'
import type { ModRef } from '@/api/types/ModRef'
import { FormDialog } from '@/components/FormDialog'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import {
  PAGE_SIZE,
  useAutomaticUpdates,
  useCheckDependencies,
  useInstallMod,
  useModSearch,
  useMods,
  useModUpdates,
  useRemoveMod,
  useRemoveOrphans,
  useUpdateMod,
} from './api'
import { formatCount, unresolvedReasonKey } from './format'

export default function ModsPage() {
  const { id = '' } = useParams()
  return <Mods key={id} id={id} />
}

function Mods({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const overview = useMods(id)
  const client=useQueryClient()
  const rollback=useMutation({
    mutationFn:(project:string)=>apiFetch('/api/v1/servers/'+id+'/mods/'+encodeURIComponent(project)+'/rollback',{method:'POST'}),
    onSuccess:()=>client.invalidateQueries({queryKey:['servers','mods',id]})
  })
  const automatic = useAutomaticUpdates(id)
  const install = useInstallMod(id)
  const update = useUpdateMod(id)
  const remove = useRemoveMod(id)
  const checkDeps = useCheckDependencies(id)
  const removeOrphans = useRemoveOrphans(id)
  const [query, setQuery] = useState('')
  const [submitted, setSubmitted] = useState('')
  const [page, setPage] = useState(0)
  const [removing, setRemoving] = useState<InstalledMod>()
  const [result, setResult] = useState<InstallResult>()
  const [checked, setChecked] = useState<DependencyCheck>()
  const [orphans, setOrphans] = useState<ModRef[]>([])

  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status
  const data = overview.data
  const canManage = server?.permissions.includes('settings') ?? false
  const updates = useModUpdates(id, canManage && !!data?.supported && data.mods.length > 0)
  const search = useModSearch(id, submitted, page, canManage && data?.supported === true)
  const busy =
    rollback.isPending || install.isPending || update.isPending || remove.isPending || checkDeps.isPending || removeOrphans.isPending
  const error = overview.error ?? rollback.error ?? automatic.error ?? install.error ?? update.error ?? remove.error ?? checkDeps.error ?? removeOrphans.error ?? search.error ?? updates.error
  const updateFor = (projectId: string) => updates.data?.find((u) => u.project_id === projectId)

  const doSearch = (e: FormEvent) => {
    e.preventDefault()
    setSubmitted(query.trim())
    setPage(0)
  }
  const doInstall = (projectId: string) => {
    setResult(undefined)
    setChecked(undefined)
    install.mutate(projectId, { onSuccess: setResult })
  }
  const doUpdate = (projectId: string) => {
    setResult(undefined)
    update.mutate(projectId, {
      onSuccess: (r) => {
        setResult(r)
      },
    })
  }

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('mods.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
      </div>

      {error && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, error)}</AlertDescription>
        </Alert>
      )}
      {overview.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}

      {data && !data.supported && (
        <Alert role="status">
          <AlertDescription>{t('mods.unsupported')}</AlertDescription>
        </Alert>
      )}
      {data?.modpack && (
        <Alert role="status">
          <AlertDescription>{t('mods.modpack', { title: data.modpack.title })}</AlertDescription>
        </Alert>
      )}
      {result && (
        <Alert role="status">
          <AlertDescription className="flex flex-col gap-1">
            <span>{t('mods.done', { title: result.installed.title, version: result.installed.version_number })}</span>
            {result.auto_installed.length > 0 && (
              <span>
                {t('mods.dependenciesInstalled', {
                  titles: result.auto_installed.map((d) => d.title).join(', '),
                })}
              </span>
            )}
            {result.unresolved.map((d) => (
              <span key={d.project_id} className="text-destructive">
                {t('mods.dependencyMissing', { title: d.title, reason: t(unresolvedReasonKey(d.reason)) })}
              </span>
            ))}
            {result.optional_dependencies.length > 0 && (
              <span>
                {t('mods.optionalDependencies', {
                  titles: result.optional_dependencies.map((d) => d.title).join(', '),
                })}
              </span>
            )}
          </AlertDescription>
        </Alert>
      )}
      {checked && (
        <Alert role="status">
          <AlertDescription className="flex flex-col gap-1">
            <span>
              {checked.installed.length === 0 && checked.unresolved.length === 0
                ? t('mods.checkDependenciesOk', { count: checked.checked })
                : checked.installed.length > 0
                  ? t('mods.dependenciesInstalled', { titles: checked.installed.map((d) => d.title).join(', ') })
                  : null}
            </span>
            {checked.unresolved.map((d) => (
              <span key={d.project_id} className="text-destructive">
                {t('mods.dependencyMissing', { title: d.title, reason: t(unresolvedReasonKey(d.reason)) })}
              </span>
            ))}
          </AlertDescription>
        </Alert>
      )}

      {data?.supported && (
        <>
          <Card>
            <CardHeader>
              <CardTitle>{t(`mods.installed.title.${data.folder === 'plugins' ? 'plugins' : 'mods'}`)}</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
              {canManage && (
                <label className="flex items-center gap-2 text-sm">
                  <Checkbox
                    checked={data.automatic}
                    disabled={automatic.isPending}
                    onCheckedChange={(checked) => automatic.mutate(checked)}
                  />
                  {t('mods.automatic')}
                </label>
              )}
              {canManage && data.mods.length > 0 && (
                <div className="flex flex-wrap items-center gap-3">
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={updates.isFetching}
                    onClick={() => void updates.refetch()}
                  >
                    <RefreshCw className={updates.isFetching ? 'animate-spin' : undefined} />
                    {t('mods.checkUpdates')}
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      setResult(undefined)
                      checkDeps.mutate(undefined, { onSuccess: setChecked })
                    }}
                  >
                    <Package />
                    {t('mods.checkDependencies')}
                  </Button>
                  {updates.isSuccess && (
                    <span className="text-sm text-muted-foreground">
                      {updates.data.length === 0
                        ? t('mods.allUpToDate')
                        : t('mods.updatesAvailable', { count: updates.data.length })}
                    </span>
                  )}
                </div>
              )}
              {data.mods.length === 0 ? (
                <p className="text-sm text-muted-foreground">{t('mods.installed.empty')}</p>
              ) : (
                <ul className="flex flex-col divide-y">
                  {data.mods.map((m) => {
                    const available = updateFor(m.project_id)
                    return (
                      <li key={m.project_id} className="flex flex-wrap items-center gap-3 py-2">
                        <Package className="size-5 shrink-0 text-muted-foreground" aria-hidden />
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate font-medium">{m.title}</span>
                            <Badge variant="outline">{m.version_number}</Badge>
                            {m.auto_installed && <Badge variant="secondary">{t('mods.dependencyBadge')}</Badge>}
                            {available && (
                              <Badge>{t('mods.newVersion', { version: available.latest.version_number })}</Badge>
                            )}
                          </div>
                          <div className="truncate text-xs text-muted-foreground">
                            {m.folder}/{m.filename}
                          </div>
                        </div>
                        {canManage && (
                          <div className="flex flex-wrap gap-1">
                            {data.rollback?.includes(m.project_id) && <Button size="sm" variant="outline" disabled={busy || status!=='stopped'} title={t('access.stop')} onClick={()=>{if(confirm(t('access.confirm')))rollback.mutate(m.project_id)}}>Rollback</Button>}
                            {available && (
                              <Button size="sm" disabled={busy} onClick={() => doUpdate(m.project_id)}>
                                <RefreshCw />
                                {t('mods.update')}
                              </Button>
                            )}
                            <Button
                              variant="ghost"
                              size="icon"
                              disabled={busy}
                              aria-label={t('mods.remove.label', { title: m.title })}
                              onClick={() => setRemoving(m)}
                            >
                              <Trash2 />
                            </Button>
                          </div>
                        )}
                      </li>
                    )
                  })}
                </ul>
              )}
            </CardContent>
          </Card>

          {canManage && (
            <Card>
              <CardHeader>
                <CardTitle>{t('mods.search.title')}</CardTitle>
              </CardHeader>
              <CardContent className="flex flex-col gap-3">
                <form onSubmit={doSearch} className="flex gap-2">
                  <Input
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder={t('mods.search.placeholder')}
                    aria-label={t('mods.search.label')}
                    maxLength={100}
                    autoComplete="off"
                  />
                  <Button type="submit" variant="outline" disabled={search.isFetching}>
                    <Search />
                    {t('mods.search.submit')}
                  </Button>
                </form>
                {search.isPending && <p className="text-sm text-muted-foreground">{t('auth.loading')}</p>}
                {submitted.trim() && search.data && search.data.hits.length === 0 && (
                  <p className="text-sm text-muted-foreground">{t('mods.search.empty')}</p>
                )}
                <ul className="flex flex-col divide-y">
                  {search.data?.hits.map((hit) => (
                    <li key={hit.project_id} className="flex items-center gap-3 py-2">
                      {hit.icon_url ? (
                        <img
                          src={hit.icon_url}
                          alt=""
                          width={40}
                          height={40}
                          loading="lazy"
                          referrerPolicy="no-referrer"
                          className="size-10 shrink-0 rounded-md bg-muted"
                        />
                      ) : (
                        <div className="size-10 shrink-0 rounded-md bg-muted" aria-hidden />
                      )}
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-medium">
                          {hit.title}{' '}
                          <span className="text-xs font-normal text-muted-foreground">
                            {t('mods.search.by', { author: hit.author })}
                          </span>
                        </div>
                        <div className="line-clamp-2 text-sm text-muted-foreground">{hit.description}</div>
                        <div className="text-xs text-muted-foreground">
                          {t('mods.search.downloads', { count: formatCount(hit.downloads) })}
                        </div>
                      </div>
                      {hit.installed ? (
                        <Badge variant="secondary">{t('mods.installedBadge')}</Badge>
                      ) : (
                        <Button size="sm" disabled={busy} onClick={() => doInstall(hit.project_id)}>
                          <Download />
                          {t('mods.install')}
                        </Button>
                      )}
                    </li>
                  ))}
                </ul>
                {search.data && search.data.total_hits > PAGE_SIZE && (
                  <div className="flex items-center justify-between">
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={page === 0 || search.isFetching}
                      onClick={() => setPage(page - 1)}
                    >
                      {t('mods.search.previous')}
                    </Button>
                    <span className="text-sm text-muted-foreground">
                      {t('mods.search.page', {
                        page: page + 1,
                        pages: Math.max(1, Math.ceil(search.data.total_hits / PAGE_SIZE)),
                      })}
                    </span>
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={(page + 1) * PAGE_SIZE >= search.data.total_hits || search.isFetching}
                      onClick={() => setPage(page + 1)}
                    >
                      {t('mods.search.next')}
                    </Button>
                  </div>
                )}
              </CardContent>
            </Card>
          )}
        </>
      )}

      {removing && (
        <FormDialog
          title={t('mods.remove.title', { title: removing.title })}
          description={t('mods.remove.description', { file: removing.filename })}
          submitLabel={t('mods.remove.action')}
          destructive
          pending={remove.isPending}
          error={remove.isError ? errorMessage(t, remove.error) : undefined}
          onSubmit={() => {
            setResult(undefined)
            remove.mutate(removing.project_id, {
              onSuccess: (r) => {
                setRemoving(undefined)
                setOrphans(r.orphans)
              },
            })
          }}
          onClose={() => setRemoving(undefined)}
        />
      )}
      {orphans.length > 0 && (
        <FormDialog
          title={t('mods.orphans.title')}
          description={t('mods.orphans.description', { titles: orphans.map((o) => o.title).join(', ') })}
          submitLabel={t('mods.orphans.action')}
          destructive
          pending={removeOrphans.isPending}
          error={removeOrphans.isError ? errorMessage(t, removeOrphans.error) : undefined}
          onSubmit={() => removeOrphans.mutate(undefined, { onSuccess: () => setOrphans([]) })}
          onClose={() => setOrphans([])}
        />
      )}
    </div>
  )
}
