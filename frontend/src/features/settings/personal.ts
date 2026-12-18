export function applyTheme() {
  const root = document.documentElement.style
  const color = localStorage.getItem('craftd-accent')
  if (color && /^#[0-9a-f]{6}$/i.test(color)) {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16))
    root.setProperty('--primary', color)
    root.setProperty('--ring', color)
    root.setProperty('--primary-foreground', r * 299 + g * 587 + b * 114 > 145000 ? '#080808' : '#fff')
  } else for (const key of ['--primary', '--ring', '--primary-foreground']) root.removeProperty(key)
  const bg = localStorage.getItem('craftd-wallpaper')
  root.setProperty(
    '--wallpaper',
    bg?.startsWith('data:image/jpeg;base64,') ? `linear-gradient(#080a10b8,#080a10df),url("${bg}")` : 'none',
  )
}

export async function wallpaper(file: File) {
  if (file.size > 10 * 1024 ** 2 || !/^image\/(jpeg|png|webp)$/.test(file.type)) throw Error()
  const image = await createImageBitmap(file)
  const canvas = document.createElement('canvas')
  const ratio = Math.min(1, 1500 / Math.max(image.width, image.height))
  canvas.width = image.width * ratio
  canvas.height = image.height * ratio
  canvas.getContext('2d')!.drawImage(image, 0, 0, canvas.width, canvas.height)
  image.close()
  localStorage.setItem('craftd-wallpaper', canvas.toDataURL('image/jpeg', 0.8))
  applyTheme()
}
