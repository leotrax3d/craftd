import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import type { ChangeResult } from '@/api/types/ChangeResult'
import type { DisciplineAction } from '@/api/types/DisciplineAction'
import type { DisciplineRequest } from '@/api/types/DisciplineRequest'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { FormDialog } from '@/components/FormDialog'
import { errorMessage } from '@/features/auth/errors'
import { isValidPlayerName, isValidReason, REASON_MAX } from './validation'

export function DisciplineDialog({ id, running }: { id: string; running: boolean }) {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [open, setOpen] = useState(false)
  const [action, setAction] = useState<DisciplineAction>('temp_ban')
  const [name, setName] = useState('')
  const [duration, setDuration] = useState('60')
  const [reason, setReason] = useState('')
  const [problem, setProblem] = useState('')
  const apply = useMutation({
    mutationFn: (body: DisciplineRequest) => apiFetch<ChangeResult>(
      `/api/v1/servers/${id}/players/discipline`, { method: 'POST', body },
    ),
    onSuccess: () => client.invalidateQueries({ queryKey: ['servers', 'players', id] }),
  })
  const effective = running ? action : 'temp_ban'
  const submit = () => {
    const minutes = Number(duration)
    if (!isValidPlayerName(name.trim()) || !isValidReason(reason) || (effective !== 'unmute' &&
      (!/^\d+$/.test(duration) || minutes < 1 || minutes > 525_600))) {
      setProblem(t('discipline.invalid'))
      return
    }
    setProblem('')
    apply.mutate({
      action: effective,
      name: name.trim(),
      minutes: effective === 'unmute' ? undefined : minutes,
      reason: reason.trim() || undefined,
    })
  }
  return (
    <>
      <Button variant="outline" className="ml-auto" onClick={() => setOpen(true)}>{t('discipline.title')}</Button>
      {open && <FormDialog title={t('discipline.title')} description={t(running ? 'discipline.plugin' : 'discipline.native')}
        submitLabel={t('discipline.apply')} pending={apply.isPending}
        error={problem || (apply.error ? errorMessage(t, apply.error) : undefined)}
        onSubmit={submit}
        onClose={() => { setOpen(false); setProblem(''); apply.reset() }}>
        <label className="grid gap-1 text-sm">
          {t('discipline.action')}
          <select className="h-9 rounded-lg border bg-background px-2" value={effective}
            onChange={event => { setAction(event.target.value as DisciplineAction); apply.reset() }}>
            <option value="temp_ban">{t('discipline.ban')}</option>
            {running && <>
              <option value="mute">{t('discipline.mute')}</option>
              <option value="unmute">{t('discipline.unmute')}</option>
            </>}
          </select>
        </label>
        <label className="grid gap-1 text-sm">
          {t('auth.username')}
          <Input value={name} onChange={event => setName(event.target.value)} />
        </label>
        {effective !== 'unmute' && <>
          <label className="grid gap-1 text-sm">
            {t('discipline.minutes')}
            <Input value={duration} inputMode="numeric" onChange={event => setDuration(event.target.value)} />
          </label>
          <label className="grid gap-1 text-sm">
            {t('discipline.reason')}
            <Input value={reason} maxLength={REASON_MAX} onChange={event => setReason(event.target.value)} />
          </label>
        </>}
        {apply.data && <p role="status" className="whitespace-pre-wrap break-words text-sm">
          {apply.data.output || t('discipline.applied')}
        </p>}
      </FormDialog>}
    </>
  )
}
