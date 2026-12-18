import { useTranslation } from 'react-i18next'

export default function BackupsPage() {
  const { t } = useTranslation()
  return (
    <div>
      <h1 className="text-2xl font-semibold tracking-tight">{t('pages.backups.title')}</h1>
      <p className="text-muted-foreground">{t('pages.backups.description')}</p>
    </div>
  )
}
