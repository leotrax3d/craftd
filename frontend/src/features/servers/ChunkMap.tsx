import { useState, useRef, useEffect } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { errorMessage } from '../auth/errors'

interface MapData {
  chunks: [number, number][]
  players: { name: string; pos: [number, number, number] }[]
}

export function ChunkMap({ id }: { id: string }) {
  const { t } = useTranslation()
  const [center, move] = useState([0, 0])
  const [span, zoom] = useState(512)
  const [terrain, setTerrain] = useState(true)
  const [failedTerrain, setFailedTerrain] = useState<string>()
  const [x, z] = center
  const image = `/api/v1/servers/${id}/terrain?x=${x}&z=${z}&span=${span}`
  const canvas = useRef<HTMLCanvasElement>(null)
  const map = useQuery({
    queryKey: ['chunks', id, x, z],
    queryFn: () => apiFetch<MapData>(`/api/v1/servers/${id}/map?x=${x}&z=${z}`),
    refetchInterval: 15000,
    retry: false,
  })
  useEffect(() => {
    const ctx = canvas.current?.getContext('2d')
    if (!ctx) return
    const scale = 1024 / span
    ctx.clearRect(0, 0, 1024, 640)
    if (!terrain || failedTerrain === image) {
      ctx.fillStyle = '#0c1522'
      ctx.fillRect(0, 0, 1024, 640)
      ctx.fillStyle = '#176050'
      for (const [a, b] of map.data?.chunks ?? [])
        ctx.fillRect(512 + (a - x) * scale, 320 + (b - z) * scale, 16 * scale - 1, 16 * scale - 1)
    }
    ctx.fillStyle = '#ffffff33'
    for (let i = 0; i < 1024; i += 128) {
      ctx.fillRect(i, 0, 1, 640)
      ctx.fillRect(0, i + 64, 1024, 1)
    }
    ctx.fillStyle = '#ffffff'
    ctx.fillRect(500, 320, 25, 1)
    ctx.fillRect(512, 308, 1, 25)
    ctx.font = 'bold 24px sans-serif'
    for (const p of map.data?.players ?? []) {
      const a = 512 + (p.pos[0] - x) * scale,
        b = 320 + (p.pos[2] - z) * scale
      ctx.fillStyle = '#ffc15b'
      ctx.beginPath()
      ctx.arc(a, b, 10, 0, 2 * Math.PI)
      ctx.fill()
      ctx.fillStyle = '#101522'
      ctx.fillRect(a + 12, b - 24, ctx.measureText(p.name).width + 14, 34)
      ctx.fillStyle = '#fff'
      ctx.fillText(p.name, a + 18, b)
    }
  }, [x, z, span, map.data, terrain, failedTerrain, image])
  return (
    <div className="space-y-3">
      <p className="text-sm text-muted-foreground">{t('tools.mapHint')}</p>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" disabled={span <= 128} onClick={() => zoom(span / 2)}>
          +
        </Button>
        <Button size="sm" disabled={span >= 1024} onClick={() => zoom(span * 2)}>
          −
        </Button>
        <Button size="sm" variant="outline" onClick={() => move([0, 0])}>
          {t('tools.origin')}
        </Button>
        <Button size="sm" variant="outline" aria-pressed={terrain} onClick={() => {
          setFailedTerrain(undefined)
          setTerrain(value => !value)
        }}>
          {t(terrain ? 'tools.showChunks' : 'tools.showTerrain')}
        </Button>
        <span className="font-mono text-xs">
          X {x} · Z {z} · {span} m
        </span>
      </div>
      {terrain && failedTerrain === image && <p role="alert" className="text-sm">{t('tools.terrainUnavailable')}</p>}
      <div className="relative overflow-hidden rounded-lg border bg-[#0c1522]">
      {terrain && <img key={image} src={image} alt="" aria-hidden
        className="pointer-events-none absolute inset-0 h-full w-full object-fill [image-rendering:pixelated]"
        onError={() => setFailedTerrain(image)} />}
      <canvas
        ref={canvas}
        width={1024}
        height={640}
        aria-label={t('tools.map')}
        className="relative w-full cursor-crosshair"
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          move([
            Math.round(x + ((e.clientX - r.left) / r.width - 0.5) * span),
            Math.round(z + (((e.clientY - r.top) / r.height - 0.5) * span * 640) / 1024),
          ])
        }}
      />
      </div>
      {map.error && <p role="alert">{errorMessage(t, map.error)}</p>}
      <div className="flex flex-wrap gap-2">
        {map.data?.players.map(({ name, pos }) => (
          <Button key={name} size="sm" variant="outline" onClick={() => move([Math.round(pos[0]), Math.round(pos[2])])}>
            {name} · {pos.map(Math.floor).join(' / ')}
          </Button>
        ))}
      </div>
    </div>
  )
}
