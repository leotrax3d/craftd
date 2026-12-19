/** State, validation and the request of the create-server wizard (no UI). */
import type { CreateServerRequest } from '@/api/types/CreateServerRequest'
import type { Difficulty } from '@/api/types/Difficulty'
import type { Gamemode } from '@/api/types/Gamemode'
import type { ScheduleRequest } from '@/api/types/ScheduleRequest'
import type { ServerType } from '@/api/types/ServerType'
import type { WorldType } from '@/api/types/WorldType'
import { modpackServerType } from '@/features/mods/format'
import type { ModpackChoice } from '@/features/mods/ModpackPicker'
import { newForm, timeToMinutes, toRequest } from '@/features/schedules/schedule'
import { isValidPlayerName } from '@/features/players/validation'
import { memoryMb } from '../format'
import {
  DEFAULT_MEMORY_MB,
  isValidName,
  isValidPort,
  isValidVersion,
  suggestPort,
} from '../validation'
import { type IconChoice, iconProblem } from './icons'
import { stripCodes } from './motd'

export const STEPS = [
  'basics',
  'software',
  'world',
  'gameplay',
  'access',
  'resources',
  'automation',
  'summary',
] as const
export type Step = (typeof STEPS)[number]
export const OPTIMIZATIONS = {
  chunky: 'chunky',
  spark: 'spark',
  lithium: 'lithium',
  ferrite_core: 'ferrite-core',
} as const
export type Optimization = keyof typeof OPTIMIZATIONS

export const DESCRIPTION_MAX = 200
export const SEED_MAX = 128
export const PLAYERS_PER_LIST = 20
export const MAX_PLAYERS_RANGE = [1, 100000] as const
export const DISTANCE_RANGE = [3, 32] as const
export const SPAWN_PROTECTION_RANGE = [0, 1000] as const
export const KEEP_RANGE = [1, 1000] as const
export const WORLD_TYPES: readonly WorldType[] = ['normal', 'flat', 'large_biomes', 'amplified']
export const GAMEMODES: readonly Gamemode[] = ['survival', 'creative', 'adventure', 'spectator']
export const DIFFICULTIES: readonly Difficulty[] = ['peaceful', 'easy', 'normal', 'hard']

export interface WizardState {
  name: string
  description: string
  icon: IconChoice

  mode: 'software' | 'modpack'
  type: ServerType
  version: string
  modpack?: ModpackChoice
  optimization: { project: Optimization; version_id: string }[]

  levelName: string
  seed: string
  worldType: WorldType
  structures: boolean
  worldZip: File | null

  gamemode: Gamemode
  difficulty: Difficulty
  hardcore: boolean
  pvp: boolean
  commandBlocks: boolean
  allowFlight: boolean
  maxPlayers: string
  viewDistance: string
  simulationDistance: string
  spawnProtection: string

  onlineMode: boolean
  whitelist: boolean
  ops: string[]
  whitelistPlayers: string[]

  memory: string
  port: string
  autopause: boolean
  autostart: boolean

  backup: boolean
  backupTime: string
  backupKeep: string
  restartAfterBackup: boolean
  restart: boolean
  restartTime: string
  restartAnnounce: boolean

  eula: boolean
}

/** Minecraft's own defaults, so an untouched wizard sends almost nothing. */
export function defaultState(usedPorts: readonly number[], icon: IconChoice = { kind: 'none' }): WizardState {
  return {
    name: '',
    description: '',
    icon,
    mode: 'software',
    type: 'PAPER',
    version: 'LATEST',
    optimization: [],
    levelName: 'world',
    seed: '',
    worldType: 'normal',
    structures: true,
    worldZip: null,
    gamemode: 'survival',
    difficulty: 'easy',
    hardcore: false,
    pvp: true,
    commandBlocks: false,
    allowFlight: false,
    maxPlayers: '20',
    viewDistance: '10',
    simulationDistance: '10',
    spawnProtection: '16',
    onlineMode: true,
    whitelist: false,
    ops: [],
    whitelistPlayers: [],
    memory: String(DEFAULT_MEMORY_MB / 1024),
    port: String(suggestPort(usedPorts)),
    autopause: true,
    autostart: true,
    backup: false,
    backupTime: '03:00',
    backupKeep: '7',
    restartAfterBackup: false,
    restart: false,
    restartTime: '04:00',
    restartAnnounce: true,
    eula: false,
  }
}

export type Problem =
  | 'name'
  | 'description'
  | 'icon'
  | 'version'
  | 'modpack'
  | 'levelName'
  | 'seed'
  | 'worldZip'
  | 'maxPlayers'
  | 'viewDistance'
  | 'simulationDistance'
  | 'spawnProtection'
  | 'tooManyPlayers'
  | 'playerName'
  | 'memory'
  | 'port'
  | 'portTaken'
  | 'time'
  | 'keep'
  | 'eula'

/** Whole number in range, from the text of a stepper field. */
export function intInRange(text: string, [min, max]: readonly [number, number]): number | undefined {
  if (!/^\d{1,9}$/.test(text.trim())) return undefined
  const n = Number(text)
  return n >= min && n <= max ? n : undefined
}

/** Mirrors the level-name rule of `properties::fields` in the backend. */
export function isValidLevelName(name: string): boolean {
  return /^(?![. ])[A-Za-z0-9 _.-]{1,64}$/.test(name) && !name.endsWith(' ')
}

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/

export function isZipName(name: string): boolean {
  return name.toLowerCase().endsWith('.zip')
}

/** The first problem of one step, if any. Everything is checked again by the backend. */
export function validateStep(
  step: Step,
  s: WizardState,
  ctx: { usedPorts: readonly number[] },
): Problem | undefined {
  switch (step) {
    case 'basics':
      if (!isValidName(s.name)) return 'name'
      if ([...s.description].length > DESCRIPTION_MAX) return 'description'
      if (s.icon.kind === 'upload' && iconProblem(s.icon.file)) return 'icon'
      return undefined
    case 'software':
      if (s.mode === 'modpack') {
        return s.modpack && modpackServerType(s.modpack.version.loaders) ? undefined : 'modpack'
      }
      return isValidVersion(s.version) ? undefined : 'version'
    case 'world':
      if (!isValidLevelName(s.levelName.trim())) return 'levelName'
      if ([...s.seed].length > SEED_MAX || CONTROL.test(s.seed)) return 'seed'
      if (s.worldZip && !isZipName(s.worldZip.name)) return 'worldZip'
      return undefined
    case 'gameplay':
      if (intInRange(s.maxPlayers, MAX_PLAYERS_RANGE) === undefined) return 'maxPlayers'
      if (intInRange(s.viewDistance, DISTANCE_RANGE) === undefined) return 'viewDistance'
      if (intInRange(s.simulationDistance, DISTANCE_RANGE) === undefined) return 'simulationDistance'
      if (intInRange(s.spawnProtection, SPAWN_PROTECTION_RANGE) === undefined) return 'spawnProtection'
      return undefined
    case 'access':
      for (const list of [s.ops, s.whitelistPlayers]) {
        if (list.length > PLAYERS_PER_LIST) return 'tooManyPlayers'
        if (!list.every(isValidPlayerName)) return 'playerName'
      }
      return undefined
    case 'resources': {
      if (Number.isNaN(memoryMb(s.memory))) return 'memory'
      const port = /^\d+$/.test(s.port) ? Number(s.port) : NaN
      if (!isValidPort(port)) return 'port'
      return ctx.usedPorts.includes(port) ? 'portTaken' : undefined
    }
    case 'automation':
      if (s.backup) {
        if (timeToMinutes(s.backupTime) === null) return 'time'
        if (intInRange(s.backupKeep, KEEP_RANGE) === undefined) return 'keep'
      }
      if (s.restart && timeToMinutes(s.restartTime) === null) return 'time'
      return undefined
    case 'summary':
      return s.eula ? undefined : 'eula'
  }
}

/** Index of the first step with a problem, or `undefined` if all are fine. */
export function firstInvalidStep(
  s: WizardState,
  ctx: { usedPorts: readonly number[] },
): { step: Step; problem: Problem } | undefined {
  for (const step of STEPS) {
    const problem = validateStep(step, s, ctx)
    if (problem) return { step, problem }
  }
  return undefined
}

/** `&` and `§` codes are not counted as characters of the MOTD text. */
export function motdPlainLength(text: string): number {
  return [...stripCodes(text)].length
}

/**
 * The create request. Settings that equal Minecraft's defaults are left out,
 * so `server.properties` only holds what the user changed. `icon` is the
 * base64 of the chosen image.
 */
export function buildRequest(s: WizardState, icon?: string, opts: { startNow: boolean } = { startNow: true }): CreateServerRequest {
  const d = defaultState([])
  const pack = s.mode === 'modpack' ? s.modpack : undefined
  const packType = pack && modpackServerType(pack.version.loaders)
  const num = (text: string) => Number(text.trim())

  const world: NonNullable<CreateServerRequest['world']> = {}
  const levelName = s.levelName.trim()
  if (levelName !== d.levelName) world.level_name = levelName
  // An uploaded world brings its own seed, type and structures.
  if (!s.worldZip) {
    if (s.seed.trim()) world.seed = s.seed.trim()
    if (s.worldType !== d.worldType) world.world_type = s.worldType
    if (s.structures !== d.structures) world.generate_structures = s.structures
  }

  const g: NonNullable<CreateServerRequest['gameplay']> = {}
  if (s.gamemode !== d.gamemode) g.gamemode = s.gamemode
  // Hardcore is always played on hard.
  const difficulty = s.hardcore ? 'hard' : s.difficulty
  if (difficulty !== d.difficulty) g.difficulty = difficulty
  if (s.hardcore) g.hardcore = true
  if (s.pvp !== d.pvp) g.pvp = s.pvp
  if (s.commandBlocks) g.command_blocks = true
  if (s.allowFlight) g.allow_flight = true
  if (s.maxPlayers !== d.maxPlayers) g.max_players = num(s.maxPlayers)
  if (s.viewDistance !== d.viewDistance) g.view_distance = num(s.viewDistance)
  if (s.simulationDistance !== d.simulationDistance) g.simulation_distance = num(s.simulationDistance)
  if (s.spawnProtection !== d.spawnProtection) g.spawn_protection = num(s.spawnProtection)

  const access: NonNullable<CreateServerRequest['access']> = {
    ops: s.ops,
    whitelist_players: s.whitelist ? s.whitelistPlayers : [],
  }
  if (!s.onlineMode) access.online_mode = false
  if (s.whitelist) access.whitelist = true
  const hasAccess = !s.onlineMode || s.whitelist || s.ops.length > 0

  const description = s.description.trim()
  return {
    name: s.name.trim(),
    // With a modpack the backend takes type and version from the pack.
    type: pack ? (packType ?? s.type) : s.type,
    version: pack ? (pack.version.game_versions[0] ?? s.version) : s.version,
    modpack: pack ? { project_id: pack.project.project_id, version_id: pack.version.id } : undefined,
    port: Number(s.port),
    memory_mb: memoryMb(s.memory),
    autopause: s.autopause,
    accept_eula: s.eula,
    description: description || undefined,
    icon,
    world: Object.keys(world).length > 0 ? world : undefined,
    gameplay: Object.keys(g).length > 0 ? g : undefined,
    access: hasAccess ? access : undefined,
    start_after_create: s.autostart && opts.startNow ? true : undefined,
    autostart: s.autostart ? undefined : false,
  }
}

/** The schedules the automation step asks for. */
export function scheduleRequests(
  s: WizardState,
  timezone: string,
  texts: readonly [string, string, string],
): ScheduleRequest[] {
  const out: ScheduleRequest[] = []
  const add = (form: ReturnType<typeof newForm>) => {
    const result = toRequest(form)
    if ('request' in result) out.push(result.request)
  }
  if (s.backup) {
    add({ ...newForm('backup', timezone, texts), time: s.backupTime, keepLast: s.backupKeep, restartAfterBackup: s.restartAfterBackup })
  }
  if (s.restart) {
    add({ ...newForm('restart', timezone, texts), time: s.restartTime, announce: s.restartAnnounce })
  }
  return out
}

interface Entry {
  name: string
  kind: string
}

/** Whether a folder listing holds a world (`level.dat`). */
export function hasLevelDat(entries: readonly Entry[]): boolean {
  return entries.some((e) => e.name === 'level.dat' && e.kind === 'file')
}

/** The only folder of a listing (macOS adds `__MACOSX` to ZIPs; it is ignored). */
export function onlyDir(entries: readonly Entry[]): string | undefined {
  const dirs = entries.filter((e) => e.kind === 'dir' && e.name !== '__MACOSX')
  return dirs.length === 1 ? dirs[0].name : undefined
}
