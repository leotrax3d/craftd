import { useTranslation } from 'react-i18next'

export default function UsersPage() {
  const { t } = useTranslation()
  return (
    <div>
      <h1 className="text-2xl font-semibold tracking-tight">{t('pages.users.title')}</h1>
      <p className="text-muted-foreground">{t('pages.users.description')}</p>
    </div>
  )
}
