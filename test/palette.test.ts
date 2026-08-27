/** Ranking rules for the command palette's fuzzy match. */
import { describe, expect, it } from 'vitest'
import { fuzzyScore } from '../src/renderer/src/components/CommandPalette.js'

describe('fuzzyScore', () => {
  it('matches a subsequence, not just a substring', () => {
    expect(fuzzyScore('Get User', 'guse')).toBeGreaterThan(0)
    expect(fuzzyScore('Get User', 'gu')).toBeGreaterThan(0)
  })

  it('rejects characters that are not there, or are out of order', () => {
    expect(fuzzyScore('Get User', 'xyz')).toBe(-1)
    expect(fuzzyScore('Get User', 'resu')).toBe(-1)
  })

  it('is case-insensitive', () => {
    expect(fuzzyScore('Get User', 'GET')).toBeGreaterThan(0)
  })

  it('scores an exact prefix above a scattered match', () => {
    expect(fuzzyScore('Create User', 'create')).toBeGreaterThan(fuzzyScore('Create User', 'cur'))
  })

  it('rewards matches at a word boundary', () => {
    // "cu" as the initials beats "cu" buried mid-word.
    expect(fuzzyScore('Create User', 'cu')).toBeGreaterThan(fuzzyScore('Accumulate', 'cu'))
  })

  it('prefers the shorter of two otherwise equal names', () => {
    expect(fuzzyScore('Users', 'users')).toBeGreaterThan(fuzzyScore('Users Administration', 'users'))
  })

  it('treats an empty query as neutral rather than a miss', () => {
    expect(fuzzyScore('anything', '')).toBe(0)
  })

  it('ranks the intended request top for a realistic query', () => {
    const names = ['List Users', 'Create User', 'Delete User', 'Gzipped', 'Huge Page']
    const best = names
      .map((name) => ({ name, score: fuzzyScore(name, 'gzip') }))
      .sort((a, b) => b.score - a.score)[0]
    expect(best?.name).toBe('Gzipped')
  })
})
