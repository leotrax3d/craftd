/** Everything the wizard does after the last step: create, import a world, schedule, start. */
import { ApiError, apiFetch } from '@/api/client'
import type { InstallResult } from '@/api/types/InstallResult'
import type { DirListing } from '@/api/types/DirListing'
import type { Server } from '@/api/types/Server'
import { uploadFile } from '@/features/files/api'
import { filesUrl } from '@/features/files/paths'
import { blobToBase64, iconBlob } from './icons'
import {
  buildRequest,
  hasLevelDat,
  onlyDir,
  OPTIMIZATIONS,
  scheduleRequests,
  type WizardState,
} from './wizard'

export type Task = 'server' | 'world' | 'optimization' | 'schedules' | 'start'
export type TaskStatus = 'pending' | 'active' | 'done' | 'failed'

const ZIP = 'craftd-world.zip'
const IMPORT_DIR = 'craftd-world-import'
const POLL_MS = 1500
const WAIT_MS = 15 * 60 * 1000

/** The tasks a state needs, in order. */
export function tasksFor(s: WizardState): Task[] {
  const tasks: Task[] = ['server']
  if (s.worldZip) tasks.push('world')
  if (s.optimization.length) tasks.push('optimization')
  if (s.backup || s.restart) tasks.push('schedules')
  // A world is imported before the first start, so the wizard starts the server itself then.
  if ((s.worldZip || s.optimization.length) && s.autostart) tasks.push('start')
  return tasks
}

const post = <T = void>(path: string, body: unknown) => apiFetch<T>(path, { method: 'POST', body })

async function list(id: string, path: string) {
  return (await apiFetch<DirListing>(filesUrl(id, '', path))).entries
}

/** Uploads a world ZIP and puts it in place as the world folder (never replaces one). */
export async function importWorld(
  id: string,
  file: File,
  levelName: string,
  onProgress: (fraction: number) => void,
): Promise<void> {
  const files = `/api/v1/servers/${id}/files`
  const zip = new File([file], ZIP, { type: 'application/zip' })
  const remove = (path: string) => apiFetch<void>(filesUrl(id, '', path), { method: 'DELETE' }).catch(() => undefined)
  try {
    await uploadFile(id, '', zip, false, onProgress)
    await post(`${files}/unzip`, { path: ZIP, destination: IMPORT_DIR })
    const top = await list(id, IMPORT_DIR)
    let root = hasLevelDat(top) ? '' : undefined
    if (root === undefined) {
      const dir = onlyDir(top)
      if (dir && hasLevelDat(await list(id, `${IMPORT_DIR}/${dir}`))) root = dir
    }
    if (root === undefined) throw new ApiError(400, 'world_invalid', 'level.dat not found')
    await post(`${files}/rename`, { from: root ? `${IMPORT_DIR}/${root}` : IMPORT_DIR, to: levelName })
  } finally {
    await remove(ZIP)
    await remove(IMPORT_DIR)
  }
}

/** Polls until the container exists (the first image pull can take minutes). */
export async function waitForContainer(id: string, signal: AbortSignal): Promise<void> {
  const until = Date.now() + WAIT_MS
  while (!signal.aborted && Date.now() < until) {
    const server = await apiFetch<Server>(`/api/v1/servers/${id}`)
    if (server.status === 'failed') throw new ApiError(409, 'container_missing', 'setup failed')
    if (server.status !== 'creating') return
    await new Promise((resolve) => setTimeout(resolve, POLL_MS))
  }
  throw new ApiError(504, 'unknown', 'timeout')
}

export interface Outcome {
  id: string
  failed: Task[]
}

/**
 * Runs the whole creation. Throws if the server itself could not be created
 * (nothing exists then); later problems are reported in `failed` and the
 * server stays.
 */
export async function createServer(
  s: WizardState,
  opts: {
    timezone: string
    texts: readonly [string, string, string]
    signal: AbortSignal
    onTask: (task: Task, status: TaskStatus) => void
    onUpload: (fraction: number) => void
  },
): Promise<Outcome> {
  const { onTask } = opts
  onTask('server', 'active')
  const blob = await iconBlob(s.icon)
  const icon = blob ? await blobToBase64(blob) : undefined
  const server = await apiFetch<Server>('/api/v1/servers', {
    method: 'POST',
    body: buildRequest(s, icon, { startNow: !s.worldZip && !s.optimization.length }),
  })
  onTask('server', 'done')
  const failed: Task[] = []
  const run = async (task: Task, fn: () => Promise<void>) => {
    onTask(task, 'active')
    try {
      await fn()
      onTask(task, 'done')
    } catch {
      failed.push(task)
      onTask(task, 'failed')
    }
  }

  if (s.worldZip) {
    const zip = s.worldZip
    await run('world', () => importWorld(server.id, zip, s.levelName.trim(), opts.onUpload))
  }
  if (s.optimization.length) {
    await run('optimization', async () => {
      for (const { project, version_id } of s.optimization) {
        const result = await post<InstallResult>(`/api/v1/servers/${server.id}/mods`, {
          project_id: OPTIMIZATIONS[project], version_id,
        })
        if (result.unresolved.length) throw new ApiError(409, 'mod_dependencies_missing', project)
      }
    })
  }
  const schedules = scheduleRequests(s, opts.timezone, opts.texts)
  if (schedules.length > 0) {
    await run('schedules', async () => {
      for (const request of schedules) await post(`/api/v1/servers/${server.id}/schedules`, request)
    })
  }
  if ((s.worldZip || s.optimization.length) && s.autostart && !failed.includes('world') && !failed.includes('optimization')) {
    await run('start', async () => {
      await waitForContainer(server.id, opts.signal)
      await post(`/api/v1/servers/${server.id}/start`, undefined)
    })
  }
  return { id: server.id, failed }
}
