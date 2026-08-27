import { promises as fs } from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  createFolder,
  createRequest,
  deleteNode,
  initCollection,
  loadCollection,
  loadEnvironments,
  mergeLocalEnvironments,
  renameRequest,
  saveRequest,
  slugify
} from '../src/main/store/fs-store.js'
import { writeCollection, writeEnvironment } from '../src/main/store/write-tree.js'
import { importCollection } from '../src/main/postman/import.js'
import type { FolderNode, RequestNode } from '../src/shared/types.js'

let root: string

beforeEach(async () => {
  root = await fs.mkdtemp(path.join(os.tmpdir(), 'api-man-test-'))
})

afterEach(async () => {
  await fs.rm(root, { recursive: true, force: true })
})

describe('slugify', () => {
  it('makes a filesystem-safe name', () => {
    expect(slugify('Get User / By ID!')).toBe('get-user-by-id')
    expect(slugify('  ')).toBe('untitled')
    expect(slugify('已经')).toBe('untitled')
  })
})

describe('collection on disk', () => {
  it('initialises with a gitignore that covers local env files', async () => {
    await initCollection(root, 'My API')
    const gitignore = await fs.readFile(path.join(root, '.gitignore'), 'utf8')
    expect(gitignore).toContain('environments/*.local.yaml')

    const collection = await loadCollection(root)
    expect(collection.name).toBe('My API')
    expect(collection.children).toHaveLength(0)
  })

  it('round trips a request through the filesystem', async () => {
    await initCollection(root, 'API')
    const created = await createRequest(root, 'Get User')
    created.url = 'https://api.test/users'
    created.method = 'POST'
    created.headers = [{ name: 'Accept', value: 'application/json', enabled: true }]
    await saveRequest(created)

    const collection = await loadCollection(root)
    const loaded = collection.children[0] as RequestNode
    expect(loaded.name).toBe('Get User')
    expect(loaded.method).toBe('POST')
    expect(loaded.headers).toEqual(created.headers)
    expect(path.basename(loaded.filePath)).toBe('get-user.yaml')
  })

  it('does not overwrite an existing file with the same slug', async () => {
    await initCollection(root, 'API')
    const first = await createRequest(root, 'Ping')
    const second = await createRequest(root, 'Ping')
    expect(first.filePath).not.toBe(second.filePath)
    expect((await loadCollection(root)).children).toHaveLength(2)
  })

  it('renames the file when the request is renamed', async () => {
    await initCollection(root, 'API')
    const created = await createRequest(root, 'Old Name')
    const renamed = await renameRequest(created, 'New Name')

    expect(path.basename(renamed.filePath)).toBe('new-name.yaml')
    await expect(fs.access(created.filePath)).rejects.toThrow()

    const collection = await loadCollection(root)
    expect(collection.children).toHaveLength(1)
    expect((collection.children[0] as RequestNode).name).toBe('New Name')
  })

  it('reads nested folders', async () => {
    await initCollection(root, 'API')
    const dir = await createFolder(root, 'Users')
    await createRequest(dir, 'List')
    await createRequest(dir, 'Create')

    const collection = await loadCollection(root)
    const folder = collection.children[0] as FolderNode
    expect(folder.kind).toBe('folder')
    expect(folder.name).toBe('Users')
    expect(folder.children).toHaveLength(2)
  })

  it('ignores the environments directory and dotfiles', async () => {
    await initCollection(root, 'API')
    await fs.mkdir(path.join(root, '.hidden'), { recursive: true })
    await fs.writeFile(path.join(root, 'environments', 'dev.yaml'), 'name: dev\n')
    expect((await loadCollection(root)).children).toHaveLength(0)
  })

  it('surfaces a malformed file instead of failing the whole load', async () => {
    await initCollection(root, 'API')
    await fs.writeFile(path.join(root, 'broken.yaml'), 'name: [unclosed\n')
    await createRequest(root, 'Fine')

    const collection = await loadCollection(root)
    expect(collection.children).toHaveLength(2)
    expect(collection.children.some((n) => n.name.includes('unreadable'))).toBe(true)
  })

  it('deletes a folder and everything under it', async () => {
    await initCollection(root, 'API')
    const dir = await createFolder(root, 'Temp')
    await createRequest(dir, 'X')
    await deleteNode(dir)
    expect((await loadCollection(root)).children).toHaveLength(0)
  })
})

describe('environments', () => {
  it('merges a local file over the committed one and marks it secret', async () => {
    await initCollection(root, 'API')
    const envDir = path.join(root, 'environments')
    await fs.writeFile(path.join(envDir, 'dev.yaml'), 'name: dev\nvalues:\n  baseUrl: http://localhost\n  token: ""\n')
    await fs.writeFile(path.join(envDir, 'dev.local.yaml'), 'name: dev\nvalues:\n  token: real-secret\n')

    const merged = mergeLocalEnvironments(await loadEnvironments(root))
    expect(merged).toHaveLength(1)
    const token = merged[0]?.values.find((v) => v.name === 'token')
    expect(token?.value).toBe('real-secret')
    expect(token?.secret).toBe(true)
    expect(merged[0]?.values.find((v) => v.name === 'baseUrl')?.value).toBe('http://localhost')
  })

  it('splits secrets into a gitignored file on write', async () => {
    await initCollection(root, 'API')
    const written = await writeEnvironment(root, {
      name: 'Prod',
      filePath: '',
      local: false,
      values: [
        { name: 'baseUrl', value: 'https://api.test', enabled: true },
        { name: 'apiKey', value: 'sk-live-secret', enabled: true, secret: true }
      ]
    })

    expect(written).toHaveLength(2)
    const shared = await fs.readFile(path.join(root, 'environments', 'prod.yaml'), 'utf8')
    expect(shared).toContain('baseUrl')
    expect(shared).not.toContain('sk-live-secret')

    const local = await fs.readFile(path.join(root, 'environments', 'prod.local.yaml'), 'utf8')
    expect(local).toContain('sk-live-secret')
  })
})

describe('importing a Postman collection to disk', () => {
  const postman = JSON.stringify({
    info: { name: 'Imported API', schema: 'v2.1.0' },
    variable: [{ key: 'baseUrl', value: 'https://api.test' }],
    item: [
      {
        name: 'Users / Admin',
        item: [
          { name: 'List', request: { method: 'GET', url: '{{baseUrl}}/users' } },
          { name: 'List', request: { method: 'POST', url: '{{baseUrl}}/users' } }
        ]
      },
      { name: 'Health', request: { method: 'GET', url: '{{baseUrl}}/health' } }
    ]
  })

  it('writes the tree and reads it back identically', async () => {
    const imported = importCollection(postman)
    const result = await writeCollection(root, imported.collection)
    expect(result.requestsWritten).toBe(3)

    const loaded = await loadCollection(root)
    expect(loaded.name).toBe('Imported API')
    expect(loaded.variables).toEqual([{ name: 'baseUrl', value: 'https://api.test', enabled: true }])

    const folder = loaded.children.find((n) => n.kind === 'folder') as FolderNode
    expect(folder.name).toBe('Users / Admin')
    expect(folder.children).toHaveLength(2)
    expect(folder.children.map((c) => c.name)).toEqual(['List', 'List'])
  })

  it('gives same-named siblings distinct files', async () => {
    await writeCollection(root, importCollection(postman).collection)
    const files = await fs.readdir(path.join(root, 'users-admin'))
    expect(files.filter((f) => f.endsWith('.yaml') && f !== 'folder.yaml').sort()).toEqual([
      'list-2.yaml',
      'list.yaml'
    ])
  })

  it('keeps the original order via seq', async () => {
    await writeCollection(root, importCollection(postman).collection)
    const loaded = await loadCollection(root)
    const folder = loaded.children.find((n) => n.kind === 'folder') as FolderNode
    expect((folder.children[0] as RequestNode).method).toBe('GET')
    expect((folder.children[1] as RequestNode).method).toBe('POST')
  })
})
