import { useEffect, useMemo } from 'react'
import { type IconChoice, presetUrl } from './icons'

/** Object URL of an uploaded file, released when it changes. */
export function useIconUrl(choice: IconChoice | undefined): string | undefined {
  const file = choice?.kind === 'upload' ? choice.file : undefined
  const url = useMemo(() => (file ? URL.createObjectURL(file) : undefined), [file])
  useEffect(() => () => (url ? URL.revokeObjectURL(url) : undefined), [url])
  if (choice?.kind === 'preset') return presetUrl(choice.name)
  return url
}
