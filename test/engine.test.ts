import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { execute, statusText } from '../src/main/http/engine.js'
import { runRequest } from '../src/main/http/runner.js'
import { DEFAULT_SETTINGS, type Collection, type RequestNode } from '../src/shared/types.js'

let server: Server
let base: string

/** A tiny origin covering the response shapes the engine has to handle. */
beforeAll(async () => {
  server = createServer((req, res) => {
    const url = new URL(req.url ?? '/', 'http://localhost')

    if (url.pathname === '/json') {
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ ok: true, token: 'tok-123', query: url.searchParams.get('q') }))
      return
    }
    if (url.pathname === '/echo') {
      let body = ''
      req.on('data', (chunk) => (body += chunk))
      req.on('end', () => {
        res.writeHead(200, { 'content-type': 'application/json' })
        res.end(JSON.stringify({ method: req.method, headers: req.headers, body }))
      })
      return
    }
    if (url.pathname === '/redirect') {
      res.writeHead(302, { location: '/json' })
      res.end()
      return
    }
    if (url.pathname === '/redirect-post') {
      res.writeHead(302, { location: '/echo' })
      res.end()
      return
    }
    if (url.pathname === '/loop') {
      res.writeHead(302, { location: '/loop' })
      res.end()
      return
    }
    if (url.pathname === '/binary') {
      res.writeHead(200, { 'content-type': 'image/png' })
      res.end(Buffer.from([0x89, 0x50, 0x4e, 0x47]))
      return
    }
    if (url.pathname === '/slow') {
      setTimeout(() => {
        res.writeHead(200)
        res.end('late')
      }, 500)
      return
    }
    if (url.pathname === '/boom') {
      res.writeHead(500, { 'content-type': 'text/plain' })
      res.end('kaboom')
      return
    }
    res.writeHead(404)
    res.end('not found')
  })

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
})

afterAll(() => new Promise<void>((resolve) => server.close(() => resolve())))

describe('execute', () => {
  it('returns status, headers, body and timing', async () => {
    const res = await execute({ method: 'GET', url: `${base}/json`, headers: {} }, DEFAULT_SETTINGS)
    expect(res.status).toBe(200)
    expect(res.statusText).toBe('OK')
    expect(JSON.parse(res.body).ok).toBe(true)
    expect(res.headers['content-type']).toContain('application/json')
    expect(res.bodySize).toBeGreaterThan(0)
    expect(res.timing.totalMs).toBeGreaterThanOrEqual(0)
    expect(res.timing.firstByteMs).toBeLessThanOrEqual(res.timing.totalMs)
  })

  it('sends the body and headers it was given', async () => {
    const res = await execute(
      {
        method: 'POST',
        url: `${base}/echo`,
        headers: { 'Content-Type': 'application/json', 'X-Test': 'yes' },
        body: '{"a":1}'
      },
      DEFAULT_SETTINGS
    )
    const echoed = JSON.parse(res.body)
    expect(echoed.method).toBe('POST')
    expect(echoed.headers['x-test']).toBe('yes')
    expect(echoed.body).toBe('{"a":1}')
  })

  it('follows a redirect and reports the hop', async () => {
    const res = await execute({ method: 'GET', url: `${base}/redirect`, headers: {} }, DEFAULT_SETTINGS)
    expect(res.status).toBe(200)
    expect(res.redirects).toHaveLength(1)
    expect(res.redirects[0]).toContain('/json')
  })

  it('turns a redirected POST into a GET with no body', async () => {
    const res = await execute(
      { method: 'POST', url: `${base}/redirect-post`, headers: { 'Content-Type': 'application/json' }, body: '{"a":1}' },
      DEFAULT_SETTINGS
    )
    const echoed = JSON.parse(res.body)
    expect(echoed.method).toBe('GET')
    expect(echoed.body).toBe('')
  })

  it('stays put when redirects are turned off', async () => {
    const res = await execute(
      { method: 'GET', url: `${base}/redirect`, headers: {} },
      { ...DEFAULT_SETTINGS, followRedirects: false }
    )
    expect(res.status).toBe(302)
  })

  it('gives up on a redirect loop', async () => {
    await expect(
      execute({ method: 'GET', url: `${base}/loop`, headers: {} }, { ...DEFAULT_SETTINGS, maxRedirects: 3 })
    ).rejects.toThrow(/Too many redirects/)
  })

  it('base64-encodes a binary body', async () => {
    const res = await execute({ method: 'GET', url: `${base}/binary`, headers: {} }, DEFAULT_SETTINGS)
    expect(res.bodyIsBase64).toBe(true)
    expect(Buffer.from(res.body, 'base64').subarray(1, 4).toString()).toBe('PNG')
  })

  it('keeps a 500 as a normal response, not an error', async () => {
    const res = await execute({ method: 'GET', url: `${base}/boom`, headers: {} }, DEFAULT_SETTINGS)
    expect(res.status).toBe(500)
    expect(res.body).toBe('kaboom')
  })

  it('reports a timeout in plain language', async () => {
    await expect(
      execute({ method: 'GET', url: `${base}/slow`, headers: {} }, { ...DEFAULT_SETTINGS, timeoutMs: 50 })
    ).rejects.toThrow(/Timed out/)
  })

  it('reports a refused connection by host', async () => {
    await expect(
      execute({ method: 'GET', url: 'http://127.0.0.1:1/x', headers: {} }, DEFAULT_SETTINGS)
    ).rejects.toThrow(/Connection refused/)
  })

  it('reports an unknown host', async () => {
    await expect(
      execute({ method: 'GET', url: 'http://no-such-host.invalid/', headers: {} }, DEFAULT_SETTINGS)
    ).rejects.toThrow(/resolve host/)
  })
})

describe('statusText', () => {
  it('names known codes and classifies unknown ones', () => {
    expect(statusText(404)).toBe('Not Found')
    expect(statusText(599)).toBe('Server Error')
  })
})

function collection(): Collection {
  return {
    id: '/c',
    rootDir: '/c',
    name: 'C',
    children: [],
    headers: [],
    auth: { type: 'none' },
    variables: [],
    scripts: {}
  }
}

function request(overrides: Partial<RequestNode>): RequestNode {
  return {
    kind: 'request',
    id: '/c/r.yaml',
    filePath: '/c/r.yaml',
    name: 'R',
    method: 'GET',
    url: '',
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

describe('runRequest', () => {
  it('runs the whole pipeline and reports test results', async () => {
    const result = await runRequest(
      request({
        url: `${base}/json`,
        asserts: ['res.code === 200', 'res.json().ok === true'],
        scripts: { post: 'pm.environment.set("token", pm.response.json().token)' }
      }),
      {
        collection: collection(),
        scopes: { collection: {}, environment: {}, runtime: {} },
        settings: DEFAULT_SETTINGS
      }
    )
    expect(result.error).toBeUndefined()
    expect(result.response?.status).toBe(200)
    expect(result.tests.every((t) => t.passed)).toBe(true)
  })

  it('lets a pre-request script supply the variable the url needs', async () => {
    const scopes = { collection: {}, environment: {}, runtime: {} }
    const result = await runRequest(
      request({ url: '{{host}}/json', scripts: { pre: `pm.environment.set("host", "${base}")` } }),
      { collection: collection(), scopes, settings: DEFAULT_SETTINGS }
    )
    expect(result.response?.status).toBe(200)
  })

  it('carries a variable from one request to the next', async () => {
    const scopes = { collection: {}, environment: {}, runtime: {} }
    const context = { collection: collection(), scopes, settings: DEFAULT_SETTINGS }

    await runRequest(
      request({ url: `${base}/json`, scripts: { post: 'pm.environment.set("token", pm.response.json().token)' } }),
      context
    )
    const second = await runRequest(
      request({ url: `${base}/echo`, headers: [{ name: 'Authorization', value: 'Bearer {{token}}', enabled: true }] }),
      context
    )
    expect(JSON.parse(second.response!.body).headers.authorization).toBe('Bearer tok-123')
  })

  it('surfaces a build failure without sending anything', async () => {
    const result = await runRequest(request({ url: '{{nope}}/x' }), {
      collection: collection(),
      scopes: { collection: {}, environment: {}, runtime: {} },
      settings: DEFAULT_SETTINGS
    })
    expect(result.error).toMatch(/unresolved variable/)
    expect(result.response).toBeUndefined()
  })

  it('stops before sending when the pre-request script throws', async () => {
    const result = await runRequest(
      request({ url: `${base}/json`, scripts: { pre: 'throw new Error("bad setup")' } }),
      {
        collection: collection(),
        scopes: { collection: {}, environment: {}, runtime: {} },
        settings: DEFAULT_SETTINGS
      }
    )
    expect(result.error).toMatch(/Pre-request script failed: bad setup/)
    expect(result.response).toBeUndefined()
  })
})
