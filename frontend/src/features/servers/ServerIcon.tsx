import { Box } from 'lucide-react'
import type { Server } from '@/api/types/Server'
import { cn } from '@/lib/utils'
import { iconUrl } from './api'

/** The server's icon, or a neutral placeholder. Pixel art stays sharp. */
export function ServerIcon(props: { server: Pick<Server, 'id' | 'icon'>; className?: string }) {
  const { server } = props
  if (server.icon == null) {
    return (
      <span
        aria-hidden
        className={cn('grid size-10 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground', props.className)}
      >
        <Box className="size-1/2" />
      </span>
    )
  }
  return (
    <img
      src={iconUrl(server.id, server.icon)}
      alt=""
      width={64}
      height={64}
      loading="lazy"
      className={cn('size-10 shrink-0 rounded-md [image-rendering:pixelated]', props.className)}
    />
  )
}
