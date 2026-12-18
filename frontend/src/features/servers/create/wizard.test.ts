import { describe, expect, it } from 'vitest'
import type { ModpackChoice } from '@/features/mods/ModpackPicker'
import {
  buildRequest,
  defaultState,
  firstInvalidStep,
  hasLevelDat,
  intInRange,
  isValidLevelName,
  onlyDir,
  scheduleRequests,
  STEPS,
  validateStep,
  type WizardState,
} from './wizard'

const ctx = { usedPorts: [25565] }
const valid = (over: Partial<WizardState> = {}): WizardState => ({
  ...defaultState(ctx.usedPorts),
  name: 'Survival',
  eula: true,
  ...over,
})
const file = (name: string, size = 10, type = 'application/zip') =>
  new File([new Uint8Array(size)], name, { type })

describe('defaults', () => {
  it('suggest a free port and Minecraft defaults', () => {
    const s = defaultState([25565, 25566])
    expect(s.port).toBe('25567')
    expect(s.autopause).toBe(true)
    expect(s.onlineMode).toBe(true)
    expect(s.eula).toBe(false)
  })

  it('make a valid wizard once a name is given and the EULA is accepted', () => {
    expect(firstInvalidStep(valid(), ctx)).toBeUndefined()
    expect(firstInvalidStep(defaultState([]), ctx)).toEqual({ step: 'basics', problem: 'name' })
  })
})

describe('basics', () => {
  it('check the name, description and icon', () => {
    expect(validateStep('basics', valid({ name: '' }), ctx)).toBe('name')
    expect(validateStep('basics', valid({ name: '-bad' }), ctx)).toBe('name')
    expect(validateStep('basics', valid({ name: 'x'.repeat(33) }), ctx)).toBe('name')
    expect(validateStep('basics', valid({ description: 'x'.repeat(201) }), ctx)).toBe('description')
    expect(validateStep('basics', valid({ description: '&a'.repeat(100) }), ctx)).toBeUndefined()
    const upload = (f: File) => valid({ icon: { kind: 'upload', file: f } })
    expect(validateStep('basics', upload(file('a.png', 10, 'image/png')), ctx)).toBeUndefined()
    expect(validateStep('basics', upload(file('a.gif', 10, 'image/gif')), ctx)).toBe('icon')
    expect(validateStep('basics', upload(file('a.png', 2 * 1024 * 1024, 'image/png')), ctx)).toBe('icon')
  })
})

describe('software', () => {
  const pack = (loaders: string[]): ModpackChoice =>
    ({
      project: { project_id: 'abc', title: 'Pack' },
      version: { id: 'v1', version_number: '1.0', loaders, game_versions: ['1.20.1'] },
    }) as unknown as ModpackChoice

  it('needs a valid version or a usable modpack', () => {
    expect(validateStep('software', valid({ version: '1.21.4' }), ctx)).toBeUndefined()
    expect(validateStep('software', valid({ version: '1.21;rm' }), ctx)).toBe('version')
    expect(validateStep('software', valid({ mode: 'modpack' }), ctx)).toBe('modpack')
    expect(validateStep('software', valid({ mode: 'modpack', modpack: pack(['quilt']) }), ctx)).toBe('modpack')
    expect(validateStep('software', valid({ mode: 'modpack', modpack: pack(['fabric']) }), ctx)).toBeUndefined()
  })

  it('takes type and version from a modpack', () => {
    const req = buildRequest(valid({ mode: 'modpack', modpack: pack(['neoforge']), type: 'PAPER' }))
    expect(req.type).toBe('NEOFORGE')
    expect(req.version).toBe('1.20.1')
    expect(req.modpack).toEqual({ project_id: 'abc', version_id: 'v1' })
  })
})

describe('world', () => {
  it('mirrors the backend rules for the world name', () => {
    for (const ok of ['world', 'my world', 'world_nether-1.2', 'A']) expect(isValidLevelName(ok)).toBe(true)
    for (const bad of ['', '.hidden', ' x', 'x ', 'a/b', '../x', 'wörld', 'x'.repeat(65)]) {
      expect(isValidLevelName(bad)).toBe(false)
    }
  })

  it('checks name, seed and upload', () => {
    expect(validateStep('world', valid({ levelName: '../x' }), ctx)).toBe('levelName')
    expect(validateStep('world', valid({ seed: 'a\nb' }), ctx)).toBe('seed')
    expect(validateStep('world', valid({ seed: '9'.repeat(129) }), ctx)).toBe('seed')
    expect(validateStep('world', valid({ worldZip: file('world.tar') }), ctx)).toBe('worldZip')
    expect(validateStep('world', valid({ worldZip: file('World.ZIP') }), ctx)).toBeUndefined()
  })

  it('finds the world inside an extracted archive', () => {
    const f = (name: string) => ({ name, kind: 'file' })
    const d = (name: string) => ({ name, kind: 'dir' })
    expect(hasLevelDat([f('level.dat'), d('region')])).toBe(true)
    expect(hasLevelDat([d('level.dat')])).toBe(false)
    expect(onlyDir([d('My World')])).toBe('My World')
    expect(onlyDir([d('My World'), d('__MACOSX')])).toBe('My World')
    expect(onlyDir([d('a'), d('b')])).toBeUndefined()
    expect(onlyDir([f('x.txt')])).toBeUndefined()
  })
})

describe('gameplay', () => {
  it('keeps numbers in range', () => {
    expect(intInRange('3', [3, 32])).toBe(3)
    expect(intInRange('32', [3, 32])).toBe(32)
    for (const bad of ['2', '33', '', '1e1', '-4', '4.5', ' ', 'abc']) {
      expect(intInRange(bad, [3, 32])).toBeUndefined()
    }
    expect(validateStep('gameplay', valid({ viewDistance: '2' }), ctx)).toBe('viewDistance')
    expect(validateStep('gameplay', valid({ simulationDistance: '40' }), ctx)).toBe('simulationDistance')
    expect(validateStep('gameplay', valid({ maxPlayers: '0' }), ctx)).toBe('maxPlayers')
    expect(validateStep('gameplay', valid({ spawnProtection: '-1' }), ctx)).toBe('spawnProtection')
  })
})

describe('access', () => {
  it('checks player names and list sizes', () => {
    expect(validateStep('access', valid({ ops: ['Notch', 'Jeb_'] }), ctx)).toBeUndefined()
    expect(validateStep('access', valid({ ops: ['a b'] }), ctx)).toBe('playerName')
    expect(validateStep('access', valid({ whitelistPlayers: ['ab'] }), ctx)).toBe('playerName')
    const many = Array.from({ length: 21 }, (_, i) => `Player${String(i).padStart(2, '0')}`)
    expect(validateStep('access', valid({ ops: many }), ctx)).toBe('tooManyPlayers')
  })
})

describe('resources', () => {
  it('checks memory and the port', () => {
    expect(validateStep('resources', valid({ memory: '0.25' }), ctx)).toBe('memory')
    expect(validateStep('resources', valid({ memory: '64' }), ctx)).toBe('memory')
    expect(validateStep('resources', valid({ memory: '2,5' }), ctx)).toBeUndefined()
    expect(validateStep('resources', valid({ port: '80' }), ctx)).toBe('port')
    expect(validateStep('resources', valid({ port: '70000' }), ctx)).toBe('port')
    expect(validateStep('resources', valid({ port: '25565' }), ctx)).toBe('portTaken')
    expect(validateStep('resources', valid({ port: '25566' }), ctx)).toBeUndefined()
  })
})

describe('automation', () => {
  it('only checks what is switched on', () => {
    expect(validateStep('automation', valid({ backupTime: 'nope', backupKeep: '0' }), ctx)).toBeUndefined()
    expect(validateStep('automation', valid({ backup: true, backupTime: '25:00' }), ctx)).toBe('time')
    expect(validateStep('automation', valid({ backup: true, backupKeep: '0' }), ctx)).toBe('keep')
    expect(validateStep('automation', valid({ restart: true, restartTime: '' }), ctx)).toBe('time')
    expect(validateStep('automation', valid({ backup: true, restart: true }), ctx)).toBeUndefined()
  })

  it('builds the schedule requests', () => {
    const texts = ['a', 'b', 'c'] as const
    expect(scheduleRequests(valid(), 'UTC', texts)).toEqual([])
    const [backup, restart] = scheduleRequests(
      valid({ backup: true, backupTime: '02:30', backupKeep: '5', restart: true, restartTime: '05:00' }),
      'Europe/Berlin',
      texts,
    )
    expect(backup).toMatchObject({ kind: 'backup', frequency: 'daily', minute_of_day: 150, keep_last: 5, timezone: 'Europe/Berlin' })
    expect(restart).toMatchObject({ kind: 'restart', frequency: 'daily', minute_of_day: 300, announce: true })
    expect(restart.messages?.ten_min).toBe('a')
  })
})

describe('summary', () => {
  it('needs the EULA', () => {
    expect(validateStep('summary', valid({ eula: false }), ctx)).toBe('eula')
    expect(validateStep('summary', valid(), ctx)).toBeUndefined()
  })

  it('has a step for everything', () => {
    expect(STEPS).toHaveLength(8)
  })
})

describe('request', () => {
  it('only holds what differs from the defaults', () => {
    const req = buildRequest(valid({ name: ' Survival ' }), undefined)
    expect(req).toEqual({
      name: 'Survival',
      type: 'PAPER',
      version: 'LATEST',
      modpack: undefined,
      port: 25566,
      memory_mb: 2048,
      autopause: true,
      accept_eula: true,
      description: undefined,
      icon: undefined,
      world: undefined,
      gameplay: undefined,
      access: undefined,
      start_after_create: true,
      autostart: undefined,
    })
  })

  it('carries everything that was changed', () => {
    const req = buildRequest(
      valid({
        description: '&6Hi',
        levelName: 'smp',
        seed: ' 42 ',
        worldType: 'flat',
        structures: false,
        gamemode: 'creative',
        hardcore: true,
        difficulty: 'peaceful',
        pvp: false,
        commandBlocks: true,
        allowFlight: true,
        maxPlayers: '8',
        viewDistance: '12',
        spawnProtection: '0',
        onlineMode: false,
        whitelist: true,
        ops: ['Alice'],
        whitelistPlayers: ['Bob'],
        autostart: false,
      }),
      'QUJD',
    )
    expect(req.description).toBe('&6Hi')
    expect(req.icon).toBe('QUJD')
    expect(req.start_after_create).toBeUndefined()
    expect(req.autostart).toBe(false)
    expect(req.world).toEqual({ level_name: 'smp', seed: '42', world_type: 'flat', generate_structures: false })
    expect(req.gameplay).toEqual({
      gamemode: 'creative',
      // Hardcore is always played on hard.
      difficulty: 'hard',
      hardcore: true,
      pvp: false,
      command_blocks: true,
      allow_flight: true,
      max_players: 8,
      view_distance: 12,
      spawn_protection: 0,
    })
    expect(req.access).toEqual({
      online_mode: false,
      whitelist: true,
      ops: ['Alice'],
      whitelist_players: ['Bob'],
    })
  })

  it('leaves the whitelist players out while the whitelist is off', () => {
    const req = buildRequest(valid({ ops: ['Alice'], whitelistPlayers: ['Bob'] }))
    expect(req.access).toEqual({ ops: ['Alice'], whitelist_players: [] })
  })

  it('lets an uploaded world bring its own settings, and starts the server later', () => {
    const s = valid({ worldZip: file('w.zip'), seed: '1', worldType: 'flat', structures: false, levelName: 'imported' })
    const req = buildRequest(s, undefined, { startNow: false })
    expect(req.world).toEqual({ level_name: 'imported' })
    expect(req.start_after_create).toBeUndefined()
  })
})
