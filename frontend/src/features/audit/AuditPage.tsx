import { useState } from 'react'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { AuditEntry } from '@/api/types/AuditEntry'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { errorMessage } from '@/features/auth/errors'
import { AUDIT_PER_PAGE, useAuditLog } from '@/features/users/api'

export default function AuditPage() {
  const { t, i18n } = useTranslation()
  const [page, setPage] = useState(1)
  const audit = useAuditLog(page)
  const pages = Math.max(1, Math.ceil((audit.data?.total ?? 0) / AUDIT_PER_PAGE))
  const timeFormat = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    dateStyle: 'short',
    timeStyle: 'medium',
  })

  const action = (e: AuditEntry) =>
    t(`audit.actions.${e.action.replace('.', '_')}`, { defaultValue: e.action })
  const target = (e: AuditEntry) =>
    e.target_name ?? (e.action === 'auth.login_failed' ? t('audit.unknownUser') : '')

  return (
    <div className="flex flex-col gap-4">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">{t('pages.audit.title')}</h1>
        <p className="text-muted-foreground">{t('pages.audit.description')}</p>
      </div>

      {audit.isError && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, audit.error)}</AlertDescription>
        </Alert>
      )}
      {audit.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}

      {audit.data && (
        <>
          <div className="rounded-lg border">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>{t('audit.time')}</TableHead>
                  <TableHead>{t('audit.actor')}</TableHead>
                  <TableHead>{t('audit.action')}</TableHead>
                  <TableHead>{t('audit.target')}</TableHead>
                  <TableHead className="hidden md:table-cell">{t('audit.details')}</TableHead>
                  <TableHead className="hidden md:table-cell">{t('audit.ip')}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {audit.data.entries.length === 0 && (
                  <TableRow>
                    <TableCell colSpan={6} className="text-muted-foreground">
                      {t('audit.empty')}
                    </TableCell>
                  </TableRow>
                )}
                {audit.data.entries.map((e) => (
                  <TableRow key={e.id}>
                    <TableCell className="whitespace-nowrap text-muted-foreground">
                      {timeFormat.format(new Date(e.created_at * 1000))}
                    </TableCell>
                    <TableCell>{e.actor_username ?? '–'}</TableCell>
                    <TableCell>{action(e)}</TableCell>
                    <TableCell>{target(e)}</TableCell>
                    <TableCell className="hidden font-mono text-xs md:table-cell">
                      {e.details}
                    </TableCell>
                    <TableCell className="hidden font-mono text-xs md:table-cell">{e.ip}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
          <div className="flex items-center justify-end gap-2">
            <span className="text-sm text-muted-foreground">
              {t('audit.page', { page, pages })}
            </span>
            <Button
              variant="outline"
              size="icon"
              aria-label={t('audit.previous')}
              disabled={page <= 1}
              onClick={() => setPage((p) => p - 1)}
            >
              <ChevronLeft />
            </Button>
            <Button
              variant="outline"
              size="icon"
              aria-label={t('audit.next')}
              disabled={page >= pages || audit.isPlaceholderData}
              onClick={() => setPage((p) => p + 1)}
            >
              <ChevronRight />
            </Button>
          </div>
        </>
      )}
    </div>
  )
}
