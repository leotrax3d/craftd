import { Spark } from '../servers/LiveGameplay'
import { analyze } from './lag'
import { useMemo, useState } from 'react'
import { ArrowLeft } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams } from 'react-router-dom'
import type { StatsRange } from '@/api/types/StatsRange'
import type { StatsSeries } from '@/api/types/StatsSeries'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import { RANGES, usePlayerStats, useStats } from './api'
import { formatDuration, formatMegabytes, formatNumber, formatRate, hasData } from './format'
import { Heatmap } from './Heatmap'
import { type ChartSeries, UPlotChart } from './UPlotChart'
import { UptimeBar } from './UptimeBar'

const GREEN = '#10b981'
const BLUE = '#38bdf8'
const AMBER = '#f59e0b'
const VIOLET = '#a78bfa'

export default function StatsPage() {
  const { id = '' } = useParams()
  return <Stats key={id} id={id} />
}

function Stats({ id }: { id: string }) {
  const { t } = useTranslation()
  const [range, setRange] = useState<StatsRange>('24h')
  const servers = useServers()
  const live = useServersLive()
  const stats = useStats(id, range)
  const lag = stats.data ? analyze(stats.data) : null
  const limit = stats.data?.mem_limit
  const memory = stats.data?.mem.filter((sample): sample is number => sample !== null) ?? []
  const pressure = limit && memory.length ? Math.round(memory.filter(sample => sample >= limit * 0.9).length / memory.length * 100) : null
  const players = usePlayerStats(id, range)
  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to={`/servers/${id}`} />} aria-label={t('serverUi.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('stats.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
        <div className="ml-auto flex gap-1" role="group" aria-label={t('stats.range')}>
          {RANGES.map((r) => (
            <Button
              key={r}
              size="sm"
              variant={r === range ? 'secondary' : 'ghost'}
              aria-pressed={r === range}
              onClick={() => setRange(r)}
            >
              {t(`stats.ranges.${r}`)}
            </Button>
          ))}
        </div>
      </div>

      {stats.isError && (
        <Alert variant="destructive">
          <AlertDescription>{errorMessage(t, stats.error)}</AlertDescription>
        </Alert>
      )}
      {stats.isPending && <Skeleton className="h-64 w-full" />}
      {lag && (
        <Card>
          <CardHeader>
            <CardTitle>
              {t('tools.lag')} · {lag.slow} / {lag.sampled}
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-2 text-sm">
            <p>{t('tools.limits')}</p>
            {lag.hints.map((h) => (
              <p key={h}>{t('tools.' + h)}</p>
            ))}
          </CardContent>
        </Card>
      )}
      {pressure !== null && <Card>
        <CardContent className="space-y-2 pt-4 text-sm">
          <p>{t('publicStatus.memory', { percent: pressure })}</p>
          {pressure >= 20 && <p>{t('publicStatus.memoryAdvice')}</p>}
        </CardContent>
      </Card>}
      {stats.data && <Charts data={stats.data} />}
      {server?.permissions.includes("console") && <Spark id={id} running={status === "running"} />}

      <div className="grid gap-4 lg:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>{t('stats.topPlayers')}</CardTitle>
          </CardHeader>
          <CardContent>
            {players.data?.top.length ? (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>{t('stats.player')}</TableHead>
                    <TableHead className="text-right">{t('stats.playtime')}</TableHead>
                    <TableHead className="text-right">{t('stats.visits')}</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {players.data.top.map((p) => (
                    <TableRow key={p.name}>
                      <TableCell className="font-medium">{p.name}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatDuration(p.seconds)}</TableCell>
                      <TableCell className="text-right tabular-nums">{p.sessions}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            ) : (
              <p className="text-sm text-muted-foreground">{t('stats.empty')}</p>
            )}
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>{t('stats.activity')}</CardTitle>
          </CardHeader>
          <CardContent>
            {players.data?.heatmap.length ? (
              <Heatmap cells={players.data.heatmap} />
            ) : (
              <p className="text-sm text-muted-foreground">{t('stats.empty')}</p>
            )}
          </CardContent>
        </Card>
      </div>
    </div>
  )
}

function ChartCard({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
      </CardHeader>
      <CardContent>{children}</CardContent>
    </Card>
  )
}

const percent = (v: number) => `${formatNumber(v)} %`
const ms = (v: number) => `${formatNumber(v)} ms`

function Charts({ data }: { data: StatsSeries }) {
  const { t } = useTranslation()
  const { ts } = data
  const first = ts[0] ?? 0
  const last = (ts[ts.length - 1] ?? 0) + data.step
  const line = (label: string, values: (number | null)[], color: string, extra?: Partial<ChartSeries>) => ({
    label,
    data: values,
    color,
    ...extra,
  })

  const charts = useMemo(() => {
    const peak = data.step > 30
    const list: {
      key: string
      title: string
      series: ChartSeries[]
      format: (v: number) => string
      max?: number
      min?: number
      integer?: boolean
    }[] = [
      {
        key: 'players',
        title: t('stats.players'),
        series: [
          line(t('stats.avg'), data.players, GREEN, { step: true }),
          ...(peak ? [line(t('stats.peak'), data.players_max, BLUE, { step: true, dashed: true })] : []),
        ],
        format: formatNumber,
        integer: true,
      },
      {
        key: 'tps',
        title: t('stats.tps'),
        series: [
          line(t('stats.avg'), data.tps, GREEN),
          ...(peak ? [line(t('stats.min'), data.tps_min, AMBER, { dashed: true })] : []),
        ],
        format: formatNumber,
        min: 0,
      },
      {
        key: 'mspt',
        title: t('stats.mspt'),
        series: [
          line(t('stats.avg'), data.mspt, GREEN),
          ...(peak ? [line(t('stats.max'), data.mspt_max, AMBER, { dashed: true })] : []),
        ],
        format: ms,
      },
      {
        key: 'cpu',
        title: t('stats.cpu'),
        series: [
          line(t('stats.avg'), data.cpu, VIOLET),
          ...(peak ? [line(t('stats.max'), data.cpu_max, AMBER, { dashed: true })] : []),
        ],
        format: percent,
      },
      {
        key: 'mem',
        title: t('stats.memory'),
        series: [
          line(t('stats.avg'), data.mem, BLUE),
          ...(peak ? [line(t('stats.max'), data.mem_max, AMBER, { dashed: true })] : []),
        ],
        format: formatMegabytes,
        max: data.mem_limit ?? undefined,
      },
      {
        key: 'net',
        title: t('stats.network'),
        series: [line(t('stats.in'), data.rx, GREEN), line(t('stats.out'), data.tx, BLUE)],
        format: formatRate,
      },
      {
        key: 'disk',
        title: t('stats.disk'),
        series: [line(t('stats.disk'), data.disk, VIOLET, { join: true })],
        format: formatMegabytes,
      },
    ]
    return list.filter((c) => hasData(...c.series.map((s) => s.data)))
  }, [data, t])

  return (
    <>
      <Card>
        <CardContent>
          <UptimeBar segments={data.uptime} from={first} to={last} percent={data.uptime_percent} />
          <details className="mt-4 border-t pt-3 text-sm" open>
            <summary className="cursor-pointer font-medium">{t('stats.sleepEvents.title')}</summary>
            {data.sleep_events.length ? (
              <ol className="mt-2 max-h-56 divide-y overflow-auto">
                {data.sleep_events.map(event => (
                  <li key={event.ts} className="flex flex-wrap justify-between gap-2 py-2">
                    <span>{t(event.sleeping ? 'stats.sleepEvents.sleeping' : 'stats.sleepEvents.awake')}</span>
                    <time className="text-muted-foreground" dateTime={new Date(event.ts * 1000).toISOString()}>
                      {new Date(event.ts * 1000).toLocaleString()}
                    </time>
                  </li>
                ))}
              </ol>
            ) : <p className="mt-2 text-muted-foreground">{t('stats.sleepEvents.empty')}</p>}
          </details>
        </CardContent>
      </Card>
      {charts.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t('stats.empty')}</p>
      ) : (
        <div className="grid gap-4 lg:grid-cols-2">
          {charts.map((c) => (
            <ChartCard key={c.key} title={c.title}>
              <UPlotChart ts={ts} series={c.series} format={c.format} min={c.min} max={c.max} integer={c.integer} />
            </ChartCard>
          ))}
        </div>
      )}
    </>
  )
}
