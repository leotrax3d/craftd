import type { JobView } from '@/api/types/JobView'

/** Percent done (0-100), or `null` while the total is unknown. */
export function percent(job: Pick<JobView, 'bytes_done' | 'bytes_total'>): number | null {
  if (!job.bytes_total) return null
  return Math.min(100, Math.floor((job.bytes_done / job.bytes_total) * 100))
}

/** Phases in which bytes are being processed, so a bar makes sense. */
export function hasByteProgress(phase: JobView['phase']): boolean {
  return phase === 'archiving' || phase === 'extracting'
}

/** Poll quickly while a job runs and slowly otherwise (milliseconds). */
export function pollInterval(jobRunning: boolean): number {
  return jobRunning ? 1500 : 10_000
}
