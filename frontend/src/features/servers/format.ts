/** The API and JVM use 1024 MiB per displayed GB. */
export function formatMb(mb: number): string {
  return `${Number((mb / 1024).toFixed(2))} GB`
}

export function memoryMb(value: string): number {
  if (!/^\d+(?:[.,]\d+)?$/.test(value)) return NaN
  const gb = Number(value.replace(',', '.'))
  return gb >= 0.5 && gb <= 32 ? Math.round(gb * 1024) : NaN
}
