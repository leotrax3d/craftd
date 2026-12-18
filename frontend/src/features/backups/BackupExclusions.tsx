import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { errorMessage } from '@/features/auth/errors'

export function BackupExclusions({ id }: { id: string }) {
  const { t } = useTranslation()
  const cache = useQueryClient()
  const key = ['backup-exclusions', id]
  const url = '/api/v1/servers/' + id + '/backup-exclusions'
  const [draft, setDraft] = useState<string>()
  const query = useQuery({ queryKey: key, queryFn: () => apiFetch<string[]>(url) })
  const save = useMutation({
    mutationFn: (paths: string[]) => apiFetch<string[]>(url, { method: 'PUT', body: paths }),
    onSuccess: (paths) => {
      cache.setQueryData(key, paths)
      setDraft(undefined)
    },
  })
  const error = query.error ?? save.error
  return (
    <form className="space-y-3 rounded-xl border bg-card p-4" onSubmit={(event) => {
      event.preventDefault()
      if (draft !== undefined) save.mutate(draft.split('\n').map((line) => line.trim()).filter(Boolean))
    }}>
      <label htmlFor="backup-exclusions" className="font-medium">{t('backupExclusions.title')}</label>
      <p id="backup-exclusions-hint" className="text-sm text-muted-foreground">{t('backupExclusions.hint')}</p>
      <textarea id="backup-exclusions" aria-describedby="backup-exclusions-hint" rows={4} maxLength={32768}
        className="w-full rounded-md border bg-background p-2 font-mono text-sm"
        value={draft ?? query.data?.join('\n') ?? ''} disabled={!query.data || save.isPending}
        onChange={(event) => { save.reset(); setDraft(event.target.value) }} />
      <Button type="submit" disabled={!query.data || save.isPending || draft === undefined}>{t('serverSettings.save')}</Button>
      {error && <p role="alert" className="text-sm text-destructive">{errorMessage(t, error)}</p>}
      {save.isSuccess && <p role="status" className="text-sm">{t('backupExclusions.saved')}</p>}
    </form>
  )
}
