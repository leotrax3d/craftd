import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { textures } from '../players/textures'
import { applyTheme, wallpaper } from './personal'

export function Personal({ admin }: { admin: boolean }) {
  const { t } = useTranslation()
  const [color, setColor] = useState(localStorage.getItem('craftd-accent') ?? '#eeeeee')
  const [message, setMessage] = useState('')
  const install = async (file?: File) => {
    setMessage(t('auth.loading'))
    try {
      setMessage(t('tools.imported', { count: await textures(file) }))
    } catch {
      setMessage(t('tools.failed'))
    }
  }
  return (
    <>
      <Card>
        <CardHeader>
          <CardTitle>{t('tools.appearance')}</CardTitle>
        </CardHeader>
        <CardContent className="space-y-4 text-sm">
          <div className="flex flex-wrap items-center gap-3">
            <label className="flex items-center gap-2">
              {t('tools.accent')}
              <input
                type="color"
                value={color}
                onChange={(e) => {
                  setColor(e.target.value)
                  localStorage.setItem('craftd-accent', e.target.value)
                  applyTheme()
                }}
              />
            </label>
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                localStorage.removeItem('craftd-wallpaper')
                localStorage.removeItem('craftd-accent')
                setColor('#eeeeee')
                applyTheme()
              }}
            >
              {t('tools.reset')}
            </Button>
          </div>
          <label className="grid gap-2">
            {t('tools.bg')}
            <Input
              type="file"
              accept="image/png,image/jpeg,image/webp"
              onChange={(e) => {
                const file = e.target.files?.[0]
                if (file) wallpaper(file).catch(() => setMessage(t('tools.failed')))
              }}
            />
          </label>
          <label className="grid gap-2">
            {t('tools.pack')}
            <Input
              type="file"
              accept=".jar,.zip"
              onChange={(e) => {
                const file = e.target.files?.[0]
                if (file) void install(file)
              }}
            />
          </label>
          <Button size="sm" variant="outline" onClick={() => void install()}>
            {t('tools.removePack')}
          </Button>
          <p role="status">{message}</p>
          <p className="text-muted-foreground">{t('tools.pwa')}</p>
        </CardContent>
      </Card>
      {admin && <Discord />}
    </>
  )
}

function Discord() {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [url, setUrl] = useState('')
  const key = ['discord']
  const status = useQuery({ queryKey: key, queryFn: () => apiFetch<boolean>('/api/v1/discord') })
  const save = useMutation({
    mutationFn: (value: string) => apiFetch<boolean>('/api/v1/discord', { method: 'POST', body: { url: value } }),
    onSuccess: (enabled) => {
      client.setQueryData(key, enabled)
      setUrl('')
    },
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>Discord · {status.data ? t('tools.on') : t('tools.off')}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-3 text-sm">
        <p>{t('tools.discord')}</p>
        <Input
          aria-label="Discord Webhook"
          type="password"
          autoComplete="off"
          placeholder="https://discord.com/api/webhooks/…"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
        />
        <div className="flex gap-2">
          <Button disabled={!url.trim() || save.isPending} onClick={() => save.mutate(url.trim())}>
            {t('tools.test')}
          </Button>
          {status.data && (
            <Button variant="outline" disabled={save.isPending} onClick={() => save.mutate('')}>
              {t('tools.disable')}
            </Button>
          )}
        </div>
        {(save.error || status.error) && <p role="alert">{t('errors.discord_failed')}</p>}
      </CardContent>
    </Card>
  )
}
