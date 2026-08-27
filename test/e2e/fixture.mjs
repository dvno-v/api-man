/** Builds a throwaway workspace and a stub API for the end-to-end run. */
import { promises as fs } from 'node:fs'
import { createServer } from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { gzipSync } from 'node:zlib'

const USERS = [
  { id: 'u_1', name: 'Grace Hopper', email: 'grace@example.com' },
  { id: 'u_2', name: 'Alan Turing', email: 'alan@example.com' }
]

/** A stub origin that requires the bearer token the collection supplies. */
export function startApi() {
  return new Promise((resolve) => {
    const server = createServer((req, res) => {
      const url = new URL(req.url, 'http://localhost')

      if (req.headers.authorization !== 'Bearer e2e-token') {
        res.writeHead(401, { 'content-type': 'application/json' })
        res.end(JSON.stringify({ error: 'bad token' }))
        return
      }

      if (req.method === 'GET' && url.pathname === '/v1/users') {
        const limit = Number(url.searchParams.get('limit') ?? USERS.length)
        res.writeHead(200, { 'content-type': 'application/json' })
        res.end(JSON.stringify({ users: USERS.slice(0, limit), total: USERS.length }, null, 2))
        return
      }

      // A minified page on a single line, like a real site's homepage. This is
      // the shape that used to lock the response viewer up.
      if (req.method === 'GET' && url.pathname === '/v1/huge') {
        const body = `<!doctype html><html>${'<div class="x">y</div>'.repeat(4000)}</html>`
        res.writeHead(200, { 'content-type': 'text/html' })
        res.end(body)
        return
      }

      if (req.method === 'GET' && url.pathname === '/v1/gzipped') {
        res.writeHead(200, {
          'content-type': 'application/json',
          'content-encoding': 'gzip'
        })
        res.end(gzipSync(JSON.stringify({ compressed: true, users: USERS })))
        return
      }

      if (req.method === 'POST' && url.pathname === '/v1/users') {
        let body = ''
        req.on('data', (chunk) => (body += chunk))
        req.on('end', () => {
          res.writeHead(201, { 'content-type': 'application/json' })
          res.end(JSON.stringify({ id: 'u_3', ...JSON.parse(body || '{}') }, null, 2))
        })
        return
      }

      res.writeHead(404, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ error: 'not found' }))
    })

    server.listen(0, '127.0.0.1', () =>
      resolve({ server, port: server.address().port, close: () => server.close() })
    )
  })
}

/** A Postman v2.1 export, so the import path is exercised for real. */
export function postmanExport(baseUrl) {
  return JSON.stringify({
    info: {
      _postman_id: 'e2e-0001',
      name: 'E2E API',
      schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json'
    },
    auth: { type: 'bearer', bearer: [{ key: 'token', value: '{{token}}' }] },
    variable: [
      { key: 'baseUrl', value: baseUrl },
      { key: 'apiVersion', value: 'v1' },
      { key: 'token', value: 'e2e-token' }
    ],
    item: [
      {
        name: 'Users',
        item: [
          {
            name: 'List Users',
            event: [
              {
                listen: 'test',
                script: {
                  exec: [
                    'pm.test("status is 200", function () {',
                    '    pm.response.to.have.status(200);',
                    '});',
                    'pm.test("returns two users", function () {',
                    '    pm.expect(pm.response.json().users.length).to.equal(2);',
                    '});',
                    'pm.collectionVariables.set("firstUserId", pm.response.json().users[0].id);'
                  ]
                }
              }
            ],
            request: {
              method: 'GET',
              header: [{ key: 'Accept', value: 'application/json' }],
              url: {
                raw: '{{baseUrl}}/{{apiVersion}}/users?limit=2',
                query: [
                  { key: 'limit', value: '2' },
                  { key: 'verbose', value: 'true', disabled: true }
                ]
              }
            }
          },
          {
            name: 'Create User',
            request: {
              method: 'POST',
              url: { raw: '{{baseUrl}}/{{apiVersion}}/users' },
              body: {
                mode: 'raw',
                raw: '{\n  "name": "Ada Lovelace"\n}',
                options: { raw: { language: 'json' } }
              }
            }
          }
        ]
      }
    ]
  })
}

/**
 * Writes the collection directly as YAML files, mirroring what the importer
 * produces. The import conversion itself is covered by the unit tests; this
 * gives the UI something real to open without driving a native file dialog.
 */
export async function seedWorkspace(baseUrl) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'api-man-e2e-'))
  const collection = path.join(root, 'collection')
  const userData = path.join(root, 'user-data')

  await fs.mkdir(path.join(collection, 'users'), { recursive: true })
  await fs.mkdir(path.join(collection, 'environments'), { recursive: true })
  await fs.mkdir(userData, { recursive: true })

  await fs.writeFile(
    path.join(collection, 'collection.yaml'),
    ['name: E2E API', 'variables:', '  apiVersion: v1', 'headers:', '  X-Client: api-man', ''].join('\n')
  )

  await fs.writeFile(
    path.join(collection, 'environments', 'local.yaml'),
    ['name: local', 'values:', `  baseUrl: ${baseUrl}`, '  token: e2e-token', ''].join('\n')
  )

  await fs.writeFile(
    path.join(collection, 'users', 'list-users.yaml'),
    [
      'name: List Users',
      'seq: 0',
      'method: GET',
      'url: "{{baseUrl}}/{{apiVersion}}/users"',
      'params:',
      '  limit: "2"',
      'headers:',
      '  Accept: application/json',
      'auth:',
      '  type: bearer',
      '  token: "{{token}}"',
      'asserts:',
      '  - res.code === 200',
      '  - res.json().users.length === 2',
      'scripts:',
      '  post: |',
      '    pm.test("first user has an id", function () {',
      '      pm.expect(pm.response.json().users[0].id).to.be.ok',
      '    })',
      '    pm.environment.set("firstUserId", pm.response.json().users[0].id)',
      ''
    ].join('\n')
  )

  await fs.writeFile(
    path.join(collection, 'users', 'create-user.yaml'),
    [
      'name: Create User',
      'seq: 1',
      'method: POST',
      'url: "{{baseUrl}}/{{apiVersion}}/users"',
      'body:',
      '  type: json',
      '  text: |',
      '    {"name": "Ada Lovelace"}',
      'auth:',
      '  type: bearer',
      '  token: "{{token}}"',
      'asserts:',
      '  - res.code === 201',
      ''
    ].join('\n')
  )

  await fs.writeFile(
    path.join(collection, 'huge-page.yaml'),
    [
      'name: Huge Page',
      'seq: 2',
      'method: GET',
      'url: "{{baseUrl}}/{{apiVersion}}/huge"',
      'auth:',
      '  type: bearer',
      '  token: "{{token}}"',
      ''
    ].join('\n')
  )

  await fs.writeFile(
    path.join(collection, 'gzipped.yaml'),
    [
      'name: Gzipped',
      'seq: 3',
      'method: GET',
      'url: "{{baseUrl}}/{{apiVersion}}/gzipped"',
      'auth:',
      '  type: bearer',
      '  token: "{{token}}"',
      'asserts:',
      '  - res.json().compressed === true',
      ''
    ].join('\n')
  )

  await fs.writeFile(
    path.join(userData, 'workspaces.json'),
    JSON.stringify(
      {
        workspaces: [{ rootDir: collection, name: 'E2E API', openedAt: Date.now() }],
        activeDir: collection,
        activeEnv: { [collection]: 'local' },
        settings: {
          timeoutMs: 15000,
          followRedirects: true,
          maxRedirects: 10,
          validateTls: true
        }
      },
      null,
      2
    )
  )

  return { root, collection, userData }
}
