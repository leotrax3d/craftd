import { useTexture } from './textures'
import {
  Apple,
  Axe,
  Box,
  BrickWall,
  Fish,
  FlaskRound,
  Gem,
  Hammer,
  Leaf,
  Pickaxe,
  Shield,
  Sword,
  Flame,
  TreePine,
  Wheat,
} from 'lucide-react'

const categories = [
  [/sword|blade/, Sword, 'text-sky-300'],
  [/pickaxe/, Pickaxe, 'text-teal-400'],
  [/axe$/, Axe, 'text-orange-400'],
  [/shovel|hoe|hammer/, Hammer, 'text-stone-400'],
  [/shield|helmet|leggings|boots|chestplate/, Shield, 'text-blue-400'],
  [/diamond|emerald|crystal|quartz/, Gem, 'text-cyan-400'],
  [/apple|melon|berries/, Apple, 'text-red-400'],
  [/fish|cod|salmon/, Fish, 'text-orange-400'],
  [/wheat|bread|seed/, Wheat, 'text-yellow-500'],
  [/torch/, Flame, 'text-amber-400'],
  [/potion|bottle/, FlaskRound, 'text-purple-400'],
  [/log|planks|wood/, TreePine, 'text-amber-600'],
  [/grass|leaves|sapling/, Leaf, 'text-green-500'],
  [/stone|brick|slate/, BrickWall, 'text-stone-400'],
] as const

export function StackIcon({ item }: { item: string }) {
  const src = useTexture(item)
  if (src)
    return <img alt="" src={src} className="size-5 object-cover object-top [image-rendering:pixelated] sm:size-9" />
  const match = categories.find(([pattern]) => pattern.test(item.split(':')[1]))
  const Icon = match?.[1] ?? Box
  return <Icon aria-hidden className={`size-4 sm:size-6 ${match?.[2] ?? 'text-muted-foreground'}`} />
}
