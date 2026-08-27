import { describe, expect, it } from 'vitest'
import { parse } from 'yaml'
import {
  environmentFromYaml,
  environmentToYaml,
  parseKeyValues,
  requestFromYaml,
  requestToYaml,
  serializeKeyValues
} from '../src/main/store/schema.js'
import type { RequestNode } from '../src/shared/types.js'

const sample: RequestNode = {
  kind: 'request',
  id: '/c/get-user.yaml',
  filePath: '/c/get-user.yaml',
  name: 'Get User',
  method: 'POST',
  url: '{{baseUrl}}/users/{{id}}',
  params: [{ name: 'verbose', value: 'true', enabled: true }],
  headers: [{ name: 'Accept', value: 'application/json', enabled: true }],
  body: { type: 'json', text: '{"a": 1}' },
  auth: { type: 'bearer', token: '{{token}}' },
  scripts: { post: 'pm.test("ok", () => {})' },
  asserts: ['res.code === 200'],
  seq: 3,
  docs: 'Fetches one user.'
}

describe('key/value blocks', () => {
  it('reads the map form', () => {
    expect(parseKeyValues({ Accept: 'application/json' })).toEqual([
      { name: 'Accept', value: 'application/json', enabled: true }
    ])
  })

  it('reads the list form, including disabled rows', () => {
    const rows = parseKeyValues([
      { name: 'A', value: '1' },
      { name: 'B', value: '2', enabled: false }
    ])
    expect(rows).toEqual([
      { name: 'A', value: '1', enabled: true },
      { name: 'B', value: '2', enabled: false }
    ])
  })

  it('coerces non-string scalars to strings', () => {
    expect(parseKeyValues({ port: 8080, debug: true })).toEqual([
      { name: 'port', value: '8080', enabled: true },
      { name: 'debug', value: 'true', enabled: true }
    ])
  })

  it('drops rows with no name', () => {
    expect(parseKeyValues([{ value: 'orphan' }])).toEqual([])
  })

  it('writes the compact map form when nothing is lost', () => {
    expect(serializeKeyValues([{ name: 'A', value: '1', enabled: true }])).toEqual({ A: '1' })
  })

  it('falls back to the list form when a row is disabled', () => {
    expect(serializeKeyValues([{ name: 'A', value: '1', enabled: false }])).toEqual([
      { name: 'A', value: '1', enabled: false }
    ])
  })

  it('falls back to the list form when names repeat', () => {
    const rows = [
      { name: 'X', value: '1', enabled: true },
      { name: 'X', value: '2', enabled: true }
    ]
    expect(Array.isArray(serializeKeyValues(rows))).toBe(true)
  })
})

describe('request round trip', () => {
  it('survives write then read unchanged', () => {
    const yaml = requestToYaml(sample)
    const back = requestFromYaml(yaml, sample.filePath, 'fallback')
    expect(back).toEqual(sample)
  })

  it('omits empty sections from the file', () => {
    const bare = requestToYaml({
      ...sample,
      params: [],
      headers: [],
      body: { type: 'none' },
      auth: { type: 'none' },
      scripts: {},
      asserts: [],
      docs: undefined
    })
    expect(bare).not.toMatch(/params|headers|body|auth|scripts|asserts|docs/)
  })

  it('defaults a file with only a url', () => {
    const request = requestFromYaml('url: https://api.test', '/c/x.yaml', 'x')
    expect(request.method).toBe('GET')
    expect(request.name).toBe('x')
    expect(request.url).toBe('https://api.test')
  })

  it('falls back to GET for an unknown method', () => {
    expect(requestFromYaml('method: TRACE', '/c/x.yaml', 'x').method).toBe('GET')
  })

  it('accepts asserts written as a block string', () => {
    const request = requestFromYaml('asserts: |\n  res.code === 200\n  res.code < 300', '/c/x.yaml', 'x')
    expect(request.asserts).toEqual(['res.code === 200', 'res.code < 300'])
  })

  it('writes scripts as readable block scalars, not escaped one-liners', () => {
    const yaml = requestToYaml({ ...sample, scripts: { pre: 'const a = 1\nconst b = 2' } })
    expect(yaml).toContain('pre: |')
    expect(yaml).not.toContain('\\n')
  })

  it('produces valid YAML', () => {
    expect(() => parse(requestToYaml(sample))).not.toThrow()
  })
})

describe('environment round trip', () => {
  it('keeps secret flags', () => {
    const env = {
      name: 'dev',
      filePath: '/c/environments/dev.yaml',
      local: true,
      values: [
        { name: 'baseUrl', value: 'http://localhost', enabled: true },
        { name: 'token', value: 'abc', enabled: true, secret: true }
      ]
    }
    expect(environmentFromYaml(environmentToYaml(env), env.filePath, 'dev', true)).toEqual(env)
  })
})
