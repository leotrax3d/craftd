import { useTranslation } from 'react-i18next'

export default function ServersPage() {
  const { t } = useTranslation()
  return (
    <div>
      <h1 className="text-2xl font-semibold tracking-tight">{t('pages.servers.title')}</h1>
      <p className="text-muted-foreground">{t('pages.servers.description')}</p>
    </div>
  )
}
