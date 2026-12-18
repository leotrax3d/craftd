import { describe, expect, it } from 'vitest'
import { parseMotd, stripCodes } from './motd'

describe('parseMotd', () => {
  it('reads color and format codes with & and §', () => {
    const [line] = parseMotd('&6Gold &lBold§r plain')
    expect(line.map((s) => [s.text, s.color, s.bold])).toEqual([
      ['Gold ', '#ffaa00', false],
      ['Bold', '#ffaa00', true],
      [' plain', undefined, false],
    ])
  })

  it('resets formats on a color and keeps other text', () => {
    const [line] = parseMotd('&lBold&cRed & more &x')
    expect(line[0]).toMatchObject({ text: 'Bold', bold: true })
    expect(line[1]).toMatchObject({ text: 'Red & more &x', color: '#ff5555', bold: false })
  })

  it('splits lines and handles codes in any case', () => {
    const lines = parseMotd('&AOne\n&Ntwo')
    expect(lines).toHaveLength(2)
    expect(lines[0][0].color).toBe('#55ff55')
    expect(lines[1][0]).toMatchObject({ text: 'two', underline: true })
  })

  it('strips codes', () => {
    expect(stripCodes('&6A§lB&zC')).toBe('AB&zC')
  })
})
