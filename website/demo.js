const toggle = document.getElementById('demo-toggle')
const status = document.getElementById('demo-status')
const log = document.getElementById('demo-log')

let running = false
toggle.hidden = false

toggle.addEventListener('click', () => {
  running = !running
  status.textContent = running ? 'Running' : 'Stopped'
  status.classList.toggle('is-running', running)
  toggle.textContent = running ? 'Stop' : 'Start'

  const event = document.createElement('li')
  event.textContent = running
    ? 'Server started. Players can now join.'
    : 'World saved. Server stopped.'
  log.append(event)

  if (log.children.length > 3) log.firstElementChild.remove()
})
