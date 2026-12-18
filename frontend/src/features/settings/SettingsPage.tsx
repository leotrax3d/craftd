import { useTranslation } from 'react-i18next'

export default function SettingsPage() {
  const { t } = useTranslation()
  return (
    <div>
      <h1 className="text-2xl font-semibold tracking-tight">{t('pages.settings.title')}</h1>
      <p className="text-muted-foreground">{t('pages.settings.description')}</p>
    </div>
  )
}
