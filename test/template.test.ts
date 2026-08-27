import { describe, expect, it } from 'vitest'
import { flatten, referencedNames, resolve } from '../src/shared/template.js'

describe('resolve', () => {
  it('substitutes a variable', () => {
    expect(resolve('{{host}}/users', { host: 'api.test' }).text).toBe('api.test/users')
  })

  it('tolerates whitespace inside the braces', () => {
    expect(resolve('{{ host }}', { host: 'x' }).text).toBe('x')
  })

  it('resolves variables that reference other variables', () => {
    const vars = { baseUrl: '{{scheme}}://{{host}}', scheme: 'https', host: 'api.test' }
    expect(resolve('{{baseUrl}}/v1', vars).text).toBe('https://api.test/v1')
  })

  it('reports unresolved names and leaves the token in place', () => {
    const result = resolve('{{a}}/{{b}}', { a: '1' })
    expect(result.text).toBe('1/{{b}}')
    expect(result.missing).toEqual(['b'])
  })

  it('stops on a reference cycle and reports it unresolved', () => {
    const result = resolve('{{a}}', { a: '{{b}}', b: '{{a}}' })
    // Terminating is the point; the leftover token is surfaced, not hidden.
    expect(result.text).toMatch(/\{\{[ab]\}\}/)
    expect(result.missing.length).toBeGreaterThan(0)
  })

  it('expands dynamic values', () => {
    expect(resolve('{{$timestamp}}', {}).text).toMatch(/^\d{10}$/)
    expect(resolve('{{$guid}}', {}).text).toMatch(/^[0-9a-f-]{36}$/)
  })

  it('leaves a string with no tokens untouched', () => {
    expect(resolve('https://api.test/v1', {}).text).toBe('https://api.test/v1')
  })
})

describe('flatten', () => {
  it('lets runtime beat environment beat collection', () => {
    const merged = flatten({
      collection: { a: 'c', b: 'c' },
      environment: { a: 'e' },
      runtime: { b: 'r' }
    })
    expect(merged).toEqual({ a: 'e', b: 'r' })
  })
})

describe('referencedNames', () => {
  it('lists each name once', () => {
    expect(referencedNames('{{a}}/{{b}}/{{a}}')).toEqual(['a', 'b'])
  })
})
