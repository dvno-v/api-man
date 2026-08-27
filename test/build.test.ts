import { describe, expect, it } from 'vitest'
import { BuildError, buildRequest, effectiveAuth } from '../src/main/http/build.js'
import type { Collection, RequestNode } from '../src/shared/types.js'

function collection(overrides: Partial<Collection> = {}): Collection {
  return {
    id: '/c',
    rootDir: '/c',
    name: 'C',
    children: [],
    headers: [],
    auth: { type: 'none' },
    variables: [],
    scripts: {},
    ...overrides
  }
}

function request(overrides: Partial<RequestNode> = {}): RequestNode {
  return {
    kind: 'request',
    id: '/c/r.yaml',
    filePath: '/c/r.yaml',
    name: 'R',
    method: 'GET',
    url: 'https://api.test/v1',
    params: [],
    headers: [],
    body: { type: 'none' },
    auth: { type: 'inherit' },
    scripts: {},
    asserts: [],
    seq: 0,
    ...overrides
  }
}

const noVars = {}

describe('url', () => {
  it('interpolates variables', () => {
    const sent = buildRequest(request({ url: '{{base}}/users' }), collection(), {
      base: 'https://api.test'
    })
    expect(sent.url).toBe('https://api.test/users')
  })

  it('assumes https when no scheme is given', () => {
    expect(buildRequest(request({ url: 'api.test/v1' }), collection(), noVars).url).toBe(
      'https://api.test/v1'
    )
  })

  it('appends enabled query params and skips disabled ones', () => {
    const sent = buildRequest(
      request({
        params: [
          { name: 'a', value: '1', enabled: true },
          { name: 'b', value: '2', enabled: false }
        ]
      }),
      collection(),
      noVars
    )
    expect(sent.url).toBe('https://api.test/v1?a=1')
  })

  it('keeps params already present in the url', () => {
    const sent = buildRequest(
      request({ url: 'https://api.test/v1?keep=1', params: [{ name: 'add', value: '2', enabled: true }] }),
      collection(),
      noVars
    )
    expect(sent.url).toContain('keep=1')
    expect(sent.url).toContain('add=2')
  })

  it('rejects an empty url', () => {
    expect(() => buildRequest(request({ url: '' }), collection(), noVars)).toThrow(BuildError)
  })

  it('rejects an unresolvable url', () => {
    expect(() => buildRequest(request({ url: 'http://{{missing}}' }), collection(), noVars)).toThrow(
      BuildError
    )
  })
})

describe('headers', () => {
  it('merges collection headers under request headers', () => {
    const sent = buildRequest(
      request({ headers: [{ name: 'X-Req', value: 'r', enabled: true }] }),
      collection({ headers: [{ name: 'X-Col', value: 'c', enabled: true }] }),
      noVars
    )
    expect(sent.headers['X-Col']).toBe('c')
    expect(sent.headers['X-Req']).toBe('r')
  })

  it('lets a request header override the collection, ignoring case', () => {
    const sent = buildRequest(
      request({ headers: [{ name: 'x-env', value: 'req', enabled: true }] }),
      collection({ headers: [{ name: 'X-Env', value: 'col', enabled: true }] }),
      noVars
    )
    expect(Object.values(sent.headers)).toContain('req')
    expect(Object.values(sent.headers)).not.toContain('col')
  })

  it('interpolates header values', () => {
    const sent = buildRequest(
      request({ headers: [{ name: 'X-Key', value: '{{key}}', enabled: true }] }),
      collection(),
      { key: 'secret' }
    )
    expect(sent.headers['X-Key']).toBe('secret')
  })
})

describe('auth', () => {
  it('inherits the collection auth', () => {
    const sent = buildRequest(
      request(),
      collection({ auth: { type: 'bearer', token: 'tok' } }),
      noVars
    )
    expect(sent.headers.Authorization).toBe('Bearer tok')
  })

  it('lets the request override the collection', () => {
    const sent = buildRequest(
      request({ auth: { type: 'bearer', token: 'own' } }),
      collection({ auth: { type: 'bearer', token: 'col' } }),
      noVars
    )
    expect(sent.headers.Authorization).toBe('Bearer own')
  })

  it('encodes basic credentials', () => {
    const sent = buildRequest(
      request({ auth: { type: 'basic', username: 'u', password: 'p' } }),
      collection(),
      noVars
    )
    expect(sent.headers.Authorization).toBe(`Basic ${Buffer.from('u:p').toString('base64')}`)
  })

  it('places an api key in the query when asked', () => {
    const sent = buildRequest(
      request({ auth: { type: 'apikey', key: 'api_key', value: 'v', placement: 'query' } }),
      collection(),
      noVars
    )
    expect(sent.url).toContain('api_key=v')
    expect(sent.headers.api_key).toBeUndefined()
  })

  it('beats a manually written Authorization header', () => {
    const sent = buildRequest(
      request({
        headers: [{ name: 'Authorization', value: 'Bearer stale', enabled: true }],
        auth: { type: 'bearer', token: 'fresh' }
      }),
      collection(),
      noVars
    )
    expect(sent.headers.Authorization).toBe('Bearer fresh')
  })

  it('resolves a doubly-inherited auth to none', () => {
    expect(effectiveAuth(request(), collection({ auth: { type: 'inherit' } }))).toEqual({
      type: 'none'
    })
  })
})

describe('body', () => {
  it('sets a json content type and interpolates', () => {
    const sent = buildRequest(
      request({ method: 'POST', body: { type: 'json', text: '{"id": "{{id}}"}' } }),
      collection(),
      { id: '7' }
    )
    expect(sent.headers['Content-Type']).toBe('application/json')
    expect(sent.body).toBe('{"id": "7"}')
  })

  it('does not overwrite an explicit content type', () => {
    const sent = buildRequest(
      request({
        method: 'POST',
        headers: [{ name: 'Content-Type', value: 'application/vnd.api+json', enabled: true }],
        body: { type: 'json', text: '{}' }
      }),
      collection(),
      noVars
    )
    expect(sent.headers['Content-Type']).toBe('application/vnd.api+json')
  })

  it('encodes urlencoded fields', () => {
    const sent = buildRequest(
      request({
        method: 'POST',
        body: {
          type: 'urlencoded',
          fields: [
            { name: 'a', value: 'x y', enabled: true },
            { name: 'skip', value: 'no', enabled: false }
          ]
        }
      }),
      collection(),
      noVars
    )
    expect(sent.body).toBe('a=x+y')
    expect(sent.headers['Content-Type']).toBe('application/x-www-form-urlencoded')
  })

  it('builds a multipart body with the supplied boundary', () => {
    const sent = buildRequest(
      request({ method: 'POST', body: { type: 'form', fields: [{ name: 'a', value: '1', enabled: true }] } }),
      collection(),
      noVars,
      { multipartBoundary: 'BOUND' }
    )
    expect(sent.headers['Content-Type']).toBe('multipart/form-data; boundary=BOUND')
    expect(sent.body).toContain('--BOUND\r\nContent-Disposition: form-data; name="a"\r\n\r\n1\r\n')
    expect(sent.body?.endsWith('--BOUND--\r\n')).toBe(true)
  })

  it('sends no body for type none', () => {
    expect(buildRequest(request(), collection(), noVars).body).toBeUndefined()
  })
})
