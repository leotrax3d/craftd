const patterns = {
  memory: /outofmemoryerror|java heap space|gc overhead limit/i,
  port: /failed to bind to port|address already in use/i,
  java: /unsupportedclassversionerror|class file version/i,
  mods: /incompatible mods|missing mandatory dependencies|could not resolve required mod/i,
  disk: /no space left on device/i,
}

export function crashAdvice(log: string) {
  return (Object.keys(patterns) as (keyof typeof patterns)[]).filter(key => patterns[key].test(log))
}
