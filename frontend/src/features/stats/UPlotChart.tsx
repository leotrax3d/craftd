import { useEffect, useRef } from 'react'
import uPlot from 'uplot'
import 'uplot/dist/uPlot.min.css'

export interface ChartSeries {
  label: string
  data: (number | null)[]
  color: string
  /** Staircase instead of straight lines, for counts. */
  step?: boolean
  dashed?: boolean
  /** Connect over missing values (for data that is only measured now and then). */
  join?: boolean
}

interface Props {
  /** Unix seconds. */
  ts: number[]
  series: ChartSeries[]
  format: (value: number) => string
  height?: number
  /** Fixed axis limits; the other one follows the data. */
  min?: number
  max?: number
  /** Whole-number ticks, for counts. */
  integer?: boolean
}

const css = (name: string, fallback: string) =>
  getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback

/** A uPlot line chart that follows the width of its container. */
export function UPlotChart({ ts, series, format, height = 160, min, max, integer }: Props) {
  const host = useRef<HTMLDivElement>(null)
  const chart = useRef<uPlot | null>(null)
  const latest = useRef({ ts, series })
  // The chart is rebuilt when its series or limits change, otherwise only the data.
  const shape = JSON.stringify(series.map((s) => [s.label, s.color, s.step, s.dashed, s.join]))

  // Declared first, so it runs before the effects that read it.
  useEffect(() => {
    latest.current = { ts, series }
  })

  useEffect(() => {
    const el = host.current
    if (!el) return
    const text = css('--muted-foreground', '#888')
    const grid = css('--border', '#8884')
    const axis = { stroke: text, grid: { stroke: grid, width: 1 }, ticks: { show: false } }
    const { ts, series } = latest.current
    const value = (_: uPlot, v: number | null) => (v === null ? '–' : format(v))
    const u = new uPlot(
      {
        width: el.clientWidth,
        height,
        padding: [8, 8, 0, 0],
        cursor: { drag: { x: false, y: false }, points: { size: 6 } },
        scales: {
          x: { time: true },
          y: { range: (_u, lo, hi) => [min ?? Math.min(0, lo), max ?? Math.max(hi, 1) * 1.1] },
        },
        axes: [
          { ...axis, size: 40 },
          {
            ...axis,
            size: 64,
            values: (_u, ticks) => ticks.map(format),
            incrs: integer ? [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000] : undefined,
          },
        ],
        series: [
          {},
          ...series.map(
            (s): uPlot.Series => ({
              label: s.label,
              stroke: s.color,
              width: 1.5,
              dash: s.dashed ? [4, 4] : undefined,
              paths: s.step ? uPlot.paths.stepped?.({ align: 1 }) : undefined,
              spanGaps: s.join ?? false,
              points: s.join ? { show: true, size: 4 } : undefined,
              value,
            }),
          ),
        ],
      },
      [ts, ...series.map((s) => s.data)] as uPlot.AlignedData,
      el,
    )
    chart.current = u
    const resize = new ResizeObserver(() => u.setSize({ width: el.clientWidth, height }))
    resize.observe(el)
    return () => {
      resize.disconnect()
      u.destroy()
      chart.current = null
    }
  }, [shape, format, min, max, height, integer])

  useEffect(() => {
    chart.current?.setData([ts, ...series.map((s) => s.data)] as uPlot.AlignedData)
  }, [ts, series])

  return <div ref={host} className="stats-chart w-full" />
}
