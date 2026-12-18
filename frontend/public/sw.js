// Online panel. Never store authenticated pages or server data.
self.addEventListener('fetch', (event) => {
  if (event.request.mode !== 'navigate' || new URL(event.request.url).pathname.startsWith('/api/')) return
  event.respondWith(
    fetch(event.request).catch(
      () =>
        new Response(
          '<!doctype html><meta name="viewport" content="width=device-width"><title>craftd</title><body style="color:white;background:#101315;font:18px system-ui;padding:2rem">craftd · Offline<br><a style="color:lightgreen" href="/servers">Reconnect</a>',
          { headers: { 'Content-Type': 'text/html;charset=UTF-8' } },
        ),
    ),
  )
})
