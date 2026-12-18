import type { StatsSeries } from '@/api/types/StatsSeries'

export function analyze(data: Pick<StatsSeries, 'tps' | 'mspt' | 'cpu' | 'mem' | 'mem_limit'>) {
  let sampled = 0,
    slow = 0,
    memory = 0,
    cpu = 0
  for (let i = 0; i < data.tps.length; i++) {
    if (data.tps[i] == null && data.mspt[i] == null) continue
    sampled++
    if ((data.tps[i] ?? 20) >= 18 && (data.mspt[i] ?? 0) <= 50) continue
    slow++
    if (data.mem_limit && (data.mem[i] ?? 0) >= 0.9 * data.mem_limit) memory++
    if ((data.cpu[i] ?? 0) >= 90) cpu++
  }
  const hints = []
  if (!sampled) hints.push('noData')
  else if (!slow) hints.push('healthy')
  else {
    if (memory * 2 >= slow) hints.push('ram')
    if (cpu * 2 >= slow) hints.push('cpu')
    if (!hints.length) hints.push('trace')
  }
  return { sampled, slow, hints }
}
