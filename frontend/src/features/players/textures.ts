import { useEffect, useState } from 'react'

type Atlas = Map<string, Blob>
function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open('craftd-personal', 1)
    req.onupgradeneeded = () => req.result.createObjectStore('textures')
    req.onerror = () => reject(req.error)
    req.onsuccess = () => resolve(req.result)
  })
}

export async function textures(file?: File) {
  const atlas: Atlas = new Map()
  if (file) {
    if (file.size > 128 * 1024 ** 2) throw Error()
    const { unzipSync } = await import('fflate')
    let total = 0
    const png = /^assets\/([\w.-]+)\/textures\/(item|block)s?\/([\w.-]+)\.png$/
    const entries = unzipSync(new Uint8Array(await file.arrayBuffer()), {
      filter(entry) {
        if (!png.test(entry.name) || entry.originalSize > 256 * 1024) return false
        total += entry.originalSize
        if (total > 24 * 1024 ** 2) throw Error()
        return true
      },
    })
    for (const [path, bytes] of Object.entries(entries)) {
      const match = png.exec(path)
      if (!match || bytes.length < 24) continue
      const header = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
      if (header.getUint32(0) !== 0x89504e47 || header.getUint32(16) > 512 || header.getUint32(20) > 2048) continue
      const key = match[1] + ':' + match[3]
      if (!atlas.has(key) || match[2] === 'item')
        atlas.set(key, new Blob([new Uint8Array(bytes)], { type: 'image/png' }))
    }
    if (!atlas.size) throw Error()
  }
  const db = await database()
  await new Promise<void>((resolve, reject) => {
    const tx = db.transaction('textures', 'readwrite')
    tx.oncomplete = () => resolve()
    tx.onabort = () => reject(tx.error)
    const store = tx.objectStore('textures')
    store.clear()
    atlas.forEach((value, key) => store.put(value, key))
  })
  db.close()
  return atlas.size
}

export function useTexture(item: string) {
  const [image, setImage] = useState<{ key: string; url: string }>()
  useEffect(() => {
    let active = true
    let url = ''
    database()
      .then((db) => {
        const req = db.transaction('textures').objectStore('textures').get(item)
        req.onsuccess = () => {
          if (active && req.result instanceof Blob) {
            url = URL.createObjectURL(req.result)
            setImage({ key: item, url })
          }
        }
        db.close()
      })
      .catch(() => {})
    return () => {
      active = false
      if (url) URL.revokeObjectURL(url)
    }
  }, [item])
  return image?.key === item ? image.url : undefined
}
