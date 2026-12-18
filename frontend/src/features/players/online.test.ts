import { describe, expect, it } from 'vitest'

import { onlineEmptyMessage } from './online'

describe('onlineEmptyMessage', () => {
  it('tells a stopped server from one that does not answer', () => {
    expect(onlineEmptyMessage('not_running', null).key).toBe('players.online.unavailable')
    expect(onlineEmptyMessage('unavailable', null).key).toBe('players.online.failed')
  })

  it('shows the count when only the server list ping answered', () => {
    expect(onlineEmptyMessage('ping', 3)).toEqual({ key: 'players.online.countOnly', values: { count: 3 } })
    expect(onlineEmptyMessage('ping', 0).key).toBe('players.online.empty')
  })

  it('says nobody is online when RCON lists nobody', () => {
    expect(onlineEmptyMessage('rcon', 0).key).toBe('players.online.empty')
  })
})
