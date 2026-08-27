/**
 * Import checks against a collection published by the Postman team, rather
 * than one written to fit this importer. It is a v2.0.0 export using string
 * URLs with inline queries — the shape hand-written fixtures tend to miss.
 *
 * Source: postmanlabs/newman, examples/sample-collection.json
 */
import { promises as fs } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterAll, describe, expect, it } from 'vitest'
import { importCollection } from '../src/main/postman/import.js'
import { exportCollection } from '../src/main/postman/export.js'
import { writeCollection } from '../src/main/store/write-tree.js'
import { loadCollection } from '../src/main/store/fs-store.js'
import { buildRequest } from '../src/main/http/build.js'
import type { RequestNode } from '../src/shared/types.js'

const here = path.dirname(fileURLToPath(import.meta.url))
const fixture = path.join(here, 'fixtures', 'newman-sample.postman_collection.json')

const temps: string[] = []
afterAll(async () => {
  await Promise.all(temps.map((dir) => fs.rm(dir, { recursive: true, force: true })))
})

async function tempDir(): Promise<string> {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'api-man-real-'))
  temps.push(dir)
  return dir
}

describe('newman sample collection', () => {
  it('imports every request with no warnings', async () => {
    const imported = importCollection(await fs.readFile(fixture, 'utf8'))
    expect(imported.collection.name).toBe('Sample Postman Collection')
    expect(imported.requestCount).toBe(3)
    expect(imported.warnings).toEqual([])
  })

  it('splits an inline query into params exactly once', async () => {
    const imported = importCollection(await fs.readFile(fixture, 'utf8'))
    const get = imported.collection.children[0] as RequestNode

    expect(get.url).toBe('https://postman-echo.com/get')
    expect(get.params).toEqual([
      { name: 'source', value: 'newman-sample-github-collection', enabled: true }
    ])

    // The built URL must carry the parameter once, not twice.
    const sent = buildRequest(get, imported.collection, {})
    expect(sent.url).toBe('https://postman-echo.com/get?source=newman-sample-github-collection')
  })

  it('keeps raw bodies and their content types', async () => {
    const imported = importCollection(await fs.readFile(fixture, 'utf8'))
    const [, textPost, jsonPost] = imported.collection.children as RequestNode[]

    expect(textPost?.body.type).toBe('text')
    expect(textPost?.headers).toContainEqual({
      name: 'Content-Type',
      value: 'text/plain',
      enabled: true
    })
    expect(jsonPost?.body.text).toContain('Duis posuere')
  })

  it('survives a full round trip through disk and back to Postman', async () => {
    const json = await fs.readFile(fixture, 'utf8')
    const imported = importCollection(json)

    const root = await tempDir()
    await writeCollection(root, imported.collection)
    const reloaded = await loadCollection(root)

    const requests = reloaded.children.filter((n) => n.kind === 'request') as RequestNode[]
    expect(requests).toHaveLength(3)
    expect(requests.map((r) => r.name)).toEqual(
      (imported.collection.children as RequestNode[]).map((r) => r.name)
    )
    for (const request of requests) expect(request.url).not.toBe('')

    const exported = importCollection(exportCollection(reloaded))
    expect(exported.requestCount).toBe(3)
    expect((exported.collection.children[0] as RequestNode).params).toEqual(
      (imported.collection.children[0] as RequestNode).params
    )
  })
})
