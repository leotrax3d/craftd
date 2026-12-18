/** Pure helpers for the file manager (paths, names, formatting). */

/** Paths are `/`-separated and relative to the server folder; `''` is the folder itself. */
export function joinPath(dir: string, name: string): string {
  return dir === '' ? name : `${dir}/${name}`
}

export function parentPath(path: string): string {
  const i = path.lastIndexOf('/')
  return i < 0 ? '' : path.slice(0, i)
}

export function baseName(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1)
}

/** Breadcrumb segments, each with the path up to and including it. */
export function breadcrumbs(path: string): { name: string; path: string }[] {
  if (path === '') return []
  const parts = path.split('/')
  return parts.map((name, i) => ({ name, path: parts.slice(0, i + 1).join('/') }))
}

/** Mirrors `files::path::validate_new_name` in the backend. */
export function isValidName(name: string): boolean {
  if (name === '' || name === '.' || name === '..') return false
  if (new TextEncoder().encode(name).length > 255) return false
  if (name.trim() !== name) return false
  // eslint-disable-next-line no-control-regex
  return !/[\u0000-\u001f\u007f-\u009f/\\:*?"<>|]/.test(name)
}

/** "1.4 MB" style sizes (1024-based). */
export function formatBytes(bytes: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit++
  }
  return unit === 0 ? `${value} B` : `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`
}

export type EditorLanguage = 'properties' | 'json' | 'yaml' | 'toml' | 'plain'

export function editorLanguage(name: string): EditorLanguage {
  const ext = name.toLowerCase().split('.').pop() ?? ''
  if (['properties', 'cfg', 'conf', 'ini', 'lang'].includes(ext)) return 'properties'
  if (['json', 'json5', 'mcmeta'].includes(ext)) return 'json'
  if (['yml', 'yaml'].includes(ext)) return 'yaml'
  if (ext === 'toml') return 'toml'
  return 'plain'
}

export function isZip(name: string): boolean {
  return name.toLowerCase().endsWith('.zip')
}

/** API URL for a file endpoint with the path as query parameter. */
export function filesUrl(serverId: string, endpoint: '' | 'content' | 'download' | 'upload', path: string): string {
  const base = `/api/v1/servers/${serverId}/files${endpoint ? `/${endpoint}` : ''}`
  return `${base}?path=${encodeURIComponent(path)}`
}
