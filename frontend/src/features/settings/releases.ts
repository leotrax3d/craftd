import { useQuery } from '@tanstack/react-query'

export const current = import.meta.env.VITE_CRAFTD_VERSION || 'dev'
export const releases = 'https://github.com/leotrax3d/craftd/releases'
const stable = /^v?(0|[1-9]\d{0,7})\.(0|[1-9]\d{0,7})\.(0|[1-9]\d{0,7})$/

export function newer(tag: string, installed: string) {
  const a = stable.exec(tag)
  const b = stable.exec(installed)
  if (!a || !b) return false
  for (let i = 1; i <= 3; i++) {
    if (a[i] !== b[i]) return Number(a[i]) > Number(b[i])
  }
  return false
}

export function useRelease(admin: boolean) {
  return useQuery({
    queryKey: ['craftd-release'],
    enabled: admin,
    staleTime: 3600000,
    refetchInterval: 3600000,
    retry: false,
    queryFn: async () => {
      const response = await fetch('https://api.github.com/repos/leotrax3d/craftd/releases/latest', {
        credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(10000),
      })
      if (!response.ok) throw new Error('Release unavailable')
      const release = await response.json()
      if (release.draft || release.prerelease || !stable.test(release.tag_name)) throw new Error('Invalid release')
      return release.tag_name as string
    },
  })
}
