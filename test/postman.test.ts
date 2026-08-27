import { describe, expect, it } from 'vitest'
import { ImportError, importCollection, importEnvironment, looksLikeEnvironment } from '../src/main/postman/import.js'
import { exportCollection, exportEnvironment } from '../src/main/postman/export.js'
import type { FolderNode, RequestNode } from '../src/shared/types.js'

/** A collection shaped like a real Postman export, exercising the awkward parts. */
const POSTMAN_EXPORT = JSON.stringify({
  info: {
    _postman_id: '1234',
    name: 'Sample API',
    schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json'
  },
  auth: { type: 'bearer', bearer: [{ key: 'token', value: '{{authToken}}' }] },
  event: [{ listen: 'prerequest', script: { exec: ['console.log("start")'] } }],
  variable: [{ key: 'baseUrl', value: 'https://api.sample.test' }],
  item: [
    {
      name: 'Auth',
      item: [
        {
          name: 'Login',
          event: [
            {
              listen: 'test',
              script: {
                exec: ['pm.test("got a token", function () {', '  pm.response.to.have.status(200);', '});']
              }
            }
          ],
          request: {
            method: 'POST',
            header: [{ key: 'Content-Type', value: 'application/json' }],
            body: {
              mode: 'raw',
              raw: '{\n  "user": "{{user}}"\n}',
              options: { raw: { language: 'json' } }
            },
            url: {
              raw: '{{baseUrl}}/login?debug=true',
              host: ['{{baseUrl}}'],
              path: ['login'],
              query: [
                { key: 'debug', value: 'true' },
                { key: 'trace', value: '1', disabled: true }
              ]
            },
            description: 'Exchanges credentials for a token.'
          }
        }
      ]
    },
    {
      name: 'Get User',
      request: {
        method: 'GET',
        header: [],
        auth: { type: 'apikey', apikey: [{ key: 'key', value: 'X-Key' }, { key: 'value', value: 'k' }, { key: 'in', value: 'header' }] },
        url: { raw: '{{baseUrl}}/users/1', host: ['{{baseUrl}}'], path: ['users', '1'] }
      }
    },
    {
      name: 'Upload',
      request: {
        method: 'POST',
        url: '{{baseUrl}}/upload',
        body: { mode: 'formdata', formdata: [{ key: 'file', type: 'file', src: '/tmp/x.png' }] }
      }
    }
  ]
})

describe('importCollection', () => {
  const result = importCollection(POSTMAN_EXPORT)
  const folder = result.collection.children[0] as FolderNode
  const login = folder.children[0] as RequestNode
  const getUser = result.collection.children[1] as RequestNode

  it('reads the collection name and variables', () => {
    expect(result.collection.name).toBe('Sample API')
    expect(result.collection.variables).toEqual([
      { name: 'baseUrl', value: 'https://api.sample.test', enabled: true }
    ])
  })

  it('counts every request across nested folders', () => {
    expect(result.requestCount).toBe(3)
  })

  it('preserves folder nesting', () => {
    expect(folder.kind).toBe('folder')
    expect(folder.name).toBe('Auth')
    expect(folder.children).toHaveLength(1)
  })

  it('keeps {{variables}} in the url untouched', () => {
    expect(login.url).toBe('{{baseUrl}}/login')
  })

  it('splits query params out of the url, keeping disabled state', () => {
    expect(login.params).toEqual([
      { name: 'debug', value: 'true', enabled: true },
      { name: 'trace', value: '1', enabled: false }
    ])
  })

  it('maps a raw json body to the json type', () => {
    expect(login.body.type).toBe('json')
    expect(login.body.text).toContain('"user": "{{user}}"')
  })

  it('joins multi-line scripts back into source', () => {
    expect(login.scripts.post).toBe(
      'pm.test("got a token", function () {\n  pm.response.to.have.status(200);\n});'
    )
    expect(result.collection.scripts.pre).toBe('console.log("start")')
  })

  it('converts collection-level bearer auth', () => {
    expect(result.collection.auth).toEqual({ type: 'bearer', token: '{{authToken}}' })
  })

  it('converts request-level api key auth', () => {
    expect(getUser.auth).toEqual({ type: 'apikey', key: 'X-Key', value: 'k', placement: 'header' })
  })

  it('leaves a request with no auth block inheriting', () => {
    expect(login.auth.type).toBe('inherit')
  })

  it('carries the description across as docs', () => {
    expect(login.docs).toBe('Exchanges credentials for a token.')
  })

  it('warns about a dropped file upload instead of failing silently', () => {
    expect(result.warnings.some((w) => w.includes('file upload'))).toBe(true)
  })

  it('rebuilds a url given only exploded parts', () => {
    const json = JSON.stringify({
      info: { name: 'X', schema: 'v2.1.0' },
      item: [{ name: 'R', request: { method: 'GET', url: { protocol: 'https', host: ['api', 'test'], path: ['a', 'b'] } } }]
    })
    expect((importCollection(json).collection.children[0] as RequestNode).url).toBe('https://api.test/a/b')
  })

  it('accepts the string shorthand for a request', () => {
    const json = JSON.stringify({ info: { name: 'X' }, item: [{ name: 'R', request: 'https://api.test' }] })
    const request = importCollection(json).collection.children[0] as RequestNode
    expect(request.url).toBe('https://api.test')
    expect(request.method).toBe('GET')
  })

  it('names a v1 collection as the problem', () => {
    expect(() => importCollection(JSON.stringify({ id: 'x', requests: [] }))).toThrow(/v1 collection/)
  })

  it('rejects json that is not a collection', () => {
    expect(() => importCollection('{"hello": true}')).toThrow(ImportError)
  })

  it('rejects malformed json', () => {
    expect(() => importCollection('{oops')).toThrow(/valid JSON/)
  })
})

describe('importEnvironment', () => {
  const json = JSON.stringify({
    name: 'Dev',
    values: [
      { key: 'baseUrl', value: 'http://localhost:3000', enabled: true, type: 'default' },
      { key: 'apiKey', value: 'sk-live-x', enabled: true, type: 'secret' },
      { key: 'off', value: '1', enabled: false, type: 'default' }
    ],
    _postman_variable_scope: 'environment'
  })

  it('reads values and marks secrets', () => {
    const env = importEnvironment(json)
    expect(env.name).toBe('Dev')
    expect(env.values).toEqual([
      { name: 'baseUrl', value: 'http://localhost:3000', enabled: true },
      { name: 'apiKey', value: 'sk-live-x', enabled: true, secret: true },
      { name: 'off', value: '1', enabled: false }
    ])
  })

  it('is distinguished from a collection', () => {
    expect(looksLikeEnvironment(json)).toBe(true)
    expect(looksLikeEnvironment(POSTMAN_EXPORT)).toBe(false)
  })
})

describe('round trip through Postman format', () => {
  it('survives import → export → import', () => {
    const first = importCollection(POSTMAN_EXPORT)
    const second = importCollection(exportCollection(first.collection))

    expect(second.collection.name).toBe(first.collection.name)
    expect(second.requestCount).toBe(first.requestCount)
    expect(second.collection.auth).toEqual(first.collection.auth)
    expect(second.collection.variables).toEqual(first.collection.variables)

    const login = (second.collection.children[0] as FolderNode).children[0] as RequestNode
    const original = (first.collection.children[0] as FolderNode).children[0] as RequestNode
    expect(login.url).toBe(original.url)
    expect(login.method).toBe(original.method)
    expect(login.params).toEqual(original.params)
    expect(login.body).toEqual(original.body)
    expect(login.scripts.post).toBe(original.scripts.post)
  })

  it('emits a v2.1 schema url Postman will accept', () => {
    const doc = JSON.parse(exportCollection(importCollection(POSTMAN_EXPORT).collection))
    expect(doc.info.schema).toContain('v2.1.0')
    expect(Array.isArray(doc.item)).toBe(true)
  })

  it('folds collection headers into each request, since v2.1 has no place for them', () => {
    const source = importCollection(POSTMAN_EXPORT).collection
    source.headers = [{ name: 'X-Client', value: 'api-man', enabled: true }]
    const doc = JSON.parse(exportCollection(source))
    const nested = doc.item[0].item[0].request.header
    expect(nested.some((h: { key: string }) => h.key === 'X-Client')).toBe(true)
  })

  it('turns declarative asserts into a test script', () => {
    const source = importCollection(POSTMAN_EXPORT).collection
    const getUser = source.children[1] as RequestNode
    getUser.asserts = ['res.code === 200']
    const doc = JSON.parse(exportCollection(source))
    const script = doc.item[1].event[0].script.exec.join('\n')
    expect(script).toContain('pm.test("res.code === 200"')
  })

  it('round trips an environment', () => {
    const env = importEnvironment(exportEnvironment({
      name: 'Dev',
      filePath: '/x',
      local: true,
      values: [{ name: 'token', value: 't', enabled: true, secret: true }]
    }))
    expect(env.values[0]).toEqual({ name: 'token', value: 't', enabled: true, secret: true })
  })
})

describe('a string url with an inline query (v2.0 style)', () => {
  const json = JSON.stringify({
    info: { name: 'X', schema: 'v2.0.0' },
    item: [
      {
        name: 'R',
        request: { method: 'GET', url: 'https://api.test/get?source=abc&page=2' }
      }
    ]
  })

  it('extracts the params exactly once, leaving no query on the url', () => {
    const request = importCollection(json).collection.children[0] as RequestNode
    // The query must not survive in both places, or it is sent twice.
    expect(request.url).toBe('https://api.test/get')
    expect(request.params).toEqual([
      { name: 'source', value: 'abc', enabled: true },
      { name: 'page', value: '2', enabled: true }
    ])
  })
})
