import { expect, test } from 'vitest'
import { group } from './filter'
test('connection noise is distinct from warnings and player corrections', () => {
  expect(group('[21:55:34] [RCON Listener #1/INFO]: Thread RCON Client /172.21.0.2 started')).toBe('rcon')
  expect(group('[RCON Client /::1 #65/INFO]: Thread RCON Client /0:0:0:0:0:0:0:1 shutting down')).toBe('rcon')
  expect(group('[RCON Client /::1 #65/WARN]: Thread RCON Client /::1 shutting down')).toBe('warn')
  expect(group('[Server thread/INFO]: Player Alex standing on air - force-sending blocks below')).toBe('air')
  expect(group('[Server thread/INFO]: <Alex> Thread RCON Client /::1 started')).toBe('chat')
})
