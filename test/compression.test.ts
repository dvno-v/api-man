import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { brotliCompressSync, deflateSync, gzipSync } from 'node:zlib'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { execute } from '../src/main/http/engine.js'
import { DEFAULT_SETTINGS } from '../src/shared/types.js'

let server: Server
let base: string
const PAYLOAD = JSON.stringify({ hello: 'world', encoded: true })

beforeAll(async () => {
  server = createServer((req, res) => {
    const send = (encoding: string, body: Buffer): void => {
      res.writeHead(200, { 'content-type': 'application/json', 'content-encoding': encoding })
      res.end(body)
    }
    if (req.url === '/gzip') return send('gzip', gzipSync(PAYLOAD))
    if (req.url === '/deflate') return send('deflate', deflateSync(PAYLOAD))
    if (req.url === '/br') return send('br', brotliCompressSync(PAYLOAD))

    res.writeHead(200, { 'content-type': 'application/json' })
    res.end(PAYLOAD)
  })
  await new Promise<void>((r) => server.listen(0, '127.0.0.1', r))
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
})

afterAll(() => new Promise<void>((r) => server.close(() => r())))

describe('compressed responses', () => {
  for (const encoding of ['gzip', 'deflate', 'br']) {
    it(`decodes a ${encoding} body`, async () => {
      const res = await execute(
        { method: 'GET', url: `${base}/${encoding}`, headers: {} },
        DEFAULT_SETTINGS
      )
      expect(JSON.parse(res.body).hello).toBe('world')
    })
  }

  it('still handles an uncompressed body', async () => {
    const res = await execute({ method: 'GET', url: `${base}/plain`, headers: {} }, DEFAULT_SETTINGS)
    expect(JSON.parse(res.body).hello).toBe('world')
  })

  it('reports the decoded size, not the wire size', async () => {
    const res = await execute({ method: 'GET', url: `${base}/gzip`, headers: {} }, DEFAULT_SETTINGS)
    expect(res.bodySize).toBe(Buffer.byteLength(PAYLOAD))
  })
})
