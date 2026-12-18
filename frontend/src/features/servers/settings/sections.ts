import { MemoryStick, Gamepad2, Globe, Info, Network, SlidersHorizontal, Timer, TriangleAlert, type LucideIcon } from 'lucide-react'

export type SectionId = 'general' | 'resources' | 'gameplay' | 'world' | 'network' | 'schedules' | 'advanced' | 'danger'

export interface Section {
  id: SectionId
  icon: LucideIcon
  /** `server.properties` keys the section edits. */
  keys: readonly string[]
}

export const SECTIONS: readonly Section[] = [
  { id: 'general', icon: Info, keys: ['motd'] },
  { id: 'resources', icon: MemoryStick, keys: [] },
  {
    id: 'gameplay',
    icon: Gamepad2,
    keys: [
      'gamemode',
      'force-gamemode',
      'difficulty',
      'hardcore',
      'pvp',
      'max-players',
      'view-distance',
      'simulation-distance',
      'allow-flight',
      'enable-command-block',
      'allow-nether',
      'spawn-monsters',
      'spawn-animals',
      'spawn-npcs',
      'player-idle-timeout',
    ],
  },
  {
    id: 'world',
    icon: Globe,
    keys: ['level-name', 'level-seed', 'generate-structures', 'spawn-protection', 'max-world-size'],
  },
  { id: 'network', icon: Network, keys: ['online-mode', 'white-list', 'enforce-whitelist'] },
  { id: 'schedules', icon: Timer, keys: [] },
  { id: 'advanced', icon: SlidersHorizontal, keys: [] },
  { id: 'danger', icon: TriangleAlert, keys: [] },
]

export const DEFAULT_SECTION: SectionId = 'general'

const ALL_KEYS = new Set(SECTIONS.flatMap((s) => s.keys))

/** Known fields no other section shows end up in Advanced. */
export const isLeftover = (key: string) => !ALL_KEYS.has(key)

/** Which sections a user may open, by their permissions on the server. */
export function visibleSections(permissions: readonly string[], canDelete: boolean): SectionId[] {
  const settings = permissions.includes('settings')
  return SECTIONS.map((s) => s.id).filter((id) => {
    if (id === 'schedules') return settings || permissions.includes('backups')
    if (id === 'danger') return settings && canDelete
    return settings
  })
}
