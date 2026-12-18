import { Legal } from '@/app/Legal'
import Alerts from './Alerts'
import { current as installedVersion, newer, useRelease } from '@/features/settings/releases'
import {
  Archive,
  Boxes,
  CircleUser,
  Languages,
  LogOut,
  ScrollText,
  Settings,
  ShieldCheck,
  Users,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { NavLink, Outlet, useNavigate } from 'react-router-dom'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import {
  Sidebar,
  SidebarContent,
  SidebarGroup,
  SidebarGroupContent,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarTrigger,
} from '@/components/ui/sidebar'
import { useLogout, useMe } from '@/features/auth/api'
import { languages } from '@/i18n'

const navItems = [
  { to: '/servers', key: 'nav.servers', icon: Boxes },
  { to: '/backups', key: 'nav.backups', icon: Archive },
  { to: '/users', key: 'nav.users', icon: Users, adminOnly: true },
  { to: '/audit', key: 'nav.audit', icon: ScrollText, adminOnly: true },
  { to: '/settings', key: 'nav.settings', icon: Settings },
]

export default function AppLayout() {
  const { t, i18n } = useTranslation()
  const current = i18n.resolvedLanguage ?? 'en'
  const navigate = useNavigate()
  const { data: me } = useMe()
  const logout = useLogout()
  const release = useRelease(me?.role === 'admin')
  const onLogout = () =>
    logout.mutate(undefined, { onSettled: () => void navigate('/login', { replace: true }) })

  return (
    <SidebarProvider>
      <Sidebar>
        <SidebarHeader className="px-4 py-3 text-lg font-semibold tracking-tight">
          {t('app.name')}
        </SidebarHeader>
        <SidebarContent>
          <SidebarGroup>
            <SidebarGroupContent>
              <SidebarMenu>
                {navItems
                  .filter((item) => !item.adminOnly || me?.role === 'admin')
                  .map(({ to, key, icon: Icon }) => (
                  <SidebarMenuItem key={to}>
                    <SidebarMenuButton render={<NavLink to={to} />}>
                      <Icon />
                      <span>{t(key)}</span>
                      {to === "/settings" && me?.role === "admin" && release.data && newer(release.data, installedVersion) && (
                        <span className="ml-auto text-xs text-emerald-500">↑ {release.data}</span>
                      )}
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        </SidebarContent>
      </Sidebar>
      <SidebarInset>
        <header className="flex h-14 items-center gap-2 border-b px-4">
          <SidebarTrigger />
          <div className="ml-auto flex items-center gap-1">
            <DropdownMenu>
              <DropdownMenuTrigger
                render={<Button variant="ghost" size="icon" aria-label={t('topbar.language')} />}
              >
                <Languages />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {languages.map((lng) => (
                  <DropdownMenuItem
                    key={lng}
                    onClick={() => void i18n.changeLanguage(lng)}
                    className={lng === current ? 'font-semibold' : undefined}
                  >
                    {lng === 'en' ? 'English' : 'Deutsch'}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
            <DropdownMenu>
              <DropdownMenuTrigger
                render={<Button variant="ghost" size="icon" aria-label={t('topbar.userMenu')} />}
              >
                <CircleUser />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {me && (
                  <DropdownMenuGroup>
                    <DropdownMenuLabel>
                      <div className="font-medium text-foreground">{me.username}</div>
                      <div className="text-xs font-normal">{t(`roles.${me.role}`)}</div>
                    </DropdownMenuLabel>
                  </DropdownMenuGroup>
                )}
                <DropdownMenuSeparator />
                <DropdownMenuItem onClick={() => void navigate('/account')}>
                  <ShieldCheck />
                  {t('topbar.account')}
                </DropdownMenuItem>
                <DropdownMenuItem onClick={onLogout} disabled={logout.isPending}>
                  <LogOut />
                  {t('topbar.logout')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </header>
        <main className="p-4 md:p-6">
          {me?.role === 'admin' && <Alerts key={me.id} user={me.id} />}
          <Outlet />
        </main>
        <Legal />
      </SidebarInset>
    </SidebarProvider>
  )
}
