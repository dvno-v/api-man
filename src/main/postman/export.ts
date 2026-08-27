/**
 * Writes our model back out as a Postman Collection v2.1 export.
 *
 * The output is what Postman's own importer accepts, so a collection can make
 * the round trip for teammates who have not switched over yet.
 */
import { randomUUID } from 'node:crypto'
import type {
  Auth,
  Body,
  Collection,
  Environment,
  KeyValue,
  RequestNode,
  Scripts,
  TreeNode
} from '@shared/types.js'
import type {
  PmAuth,
  PmBody,
  PmCollection,
  PmEnvironment,
  PmEvent,
  PmItem,
  PmUrl
} from './types.js'

const SCHEMA = 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json'

function keyValues(rows: KeyValue[]): { key: string; value: string; disabled?: boolean }[] {
  return rows
    .filter((row) => row.name !== '')
    .map((row) => ({
      key: row.name,
      value: row.value,
      ...(row.enabled ? {} : { disabled: true })
    }))
}

function exportAuth(auth: Auth): PmAuth | undefined {
  switch (auth.type) {
    case 'bearer':
      return { type: 'bearer', bearer: [{ key: 'token', value: auth.token ?? '' }] }
    case 'basic':
      return {
        type: 'basic',
        basic: [
          { key: 'username', value: auth.username ?? '' },
          { key: 'password', value: auth.password ?? '' }
        ]
      }
    case 'apikey':
      return {
        type: 'apikey',
        apikey: [
          { key: 'key', value: auth.key ?? '' },
          { key: 'value', value: auth.value ?? '' },
          { key: 'in', value: auth.placement ?? 'header' }
        ]
      }
    case 'none':
      return { type: 'noauth' }
    default:
      // `inherit` is Postman's default when the key is absent entirely.
      return undefined
  }
}

function exportBody(body: Body): PmBody | undefined {
  switch (body.type) {
    case 'json':
    case 'xml':
    case 'text':
      if (!body.text) return undefined
      return {
        mode: 'raw',
        raw: body.text,
        options: {
          raw: { language: body.type === 'json' ? 'json' : body.type === 'xml' ? 'xml' : 'text' }
        }
      }
    case 'urlencoded':
      return { mode: 'urlencoded', urlencoded: keyValues(body.fields ?? []) }
    case 'form':
      return {
        mode: 'formdata',
        formdata: keyValues(body.fields ?? []).map((f) => ({ ...f, type: 'text' }))
      }
    default:
      return undefined
  }
}

function exportScripts(scripts: Scripts): PmEvent[] | undefined {
  const events: PmEvent[] = []
  if (scripts.pre?.trim()) {
    events.push({
      listen: 'prerequest',
      script: { type: 'text/javascript', exec: scripts.pre.split('\n') }
    })
  }
  if (scripts.post?.trim()) {
    events.push({ listen: 'test', script: { type: 'text/javascript', exec: scripts.post.split('\n') } })
  }
  return events.length > 0 ? events : undefined
}

/** Declarative asserts have no Postman equivalent, so they become a test script. */
function assertsAsScript(request: RequestNode): string {
  if (request.asserts.length === 0) return ''
  return request.asserts
    .map(
      (expression) =>
        `pm.test(${JSON.stringify(expression)}, function () {\n` +
        `    pm.expect(${expression}).to.be.ok;\n` +
        `});`
    )
    .join('\n')
}

/** `raw` carries the whole URL so `{{var}}` tokens stay readable in Postman. */
function exportUrl(request: RequestNode): PmUrl {
  const query = request.params
    .filter((p) => p.enabled && p.name !== '')
    .map((p) => `${p.name}=${p.value}`)
    .join('&')

  return {
    raw: query ? `${request.url}?${query}` : request.url,
    ...(request.params.length > 0 ? { query: keyValues(request.params) } : {})
  }
}

function exportRequest(request: RequestNode): PmItem {
  const auth = exportAuth(request.auth)
  const body = exportBody(request.body)

  const scripts: Scripts = { ...request.scripts }
  const assertScript = assertsAsScript(request)
  if (assertScript) {
    scripts.post = scripts.post ? `${scripts.post}\n\n${assertScript}` : assertScript
  }
  const event = exportScripts(scripts)

  return {
    name: request.name,
    request: {
      method: request.method,
      header: keyValues(request.headers),
      url: exportUrl(request),
      ...(body ? { body } : {}),
      ...(auth ? { auth } : {}),
      ...(request.docs ? { description: request.docs } : {})
    },
    ...(event ? { event } : {})
  }
}

function exportNodes(nodes: TreeNode[]): PmItem[] {
  return nodes.map((node) =>
    node.kind === 'folder'
      ? { name: node.name, item: exportNodes(node.children) }
      : exportRequest(node)
  )
}

export function exportCollection(collection: Collection): string {
  const auth = exportAuth(collection.auth)
  const event = exportScripts(collection.scripts)

  // Collection-level headers have no v2.1 equivalent, so they are folded into
  // every request on the way out rather than being lost.
  const shared = collection.headers.filter((h) => h.enabled && h.name !== '')
  const items = exportNodes(collection.children)
  if (shared.length > 0) prependHeaders(items, keyValues(shared))

  const doc: PmCollection = {
    info: {
      _postman_id: randomUUID(),
      name: collection.name,
      schema: SCHEMA
    },
    item: items,
    ...(collection.variables.length > 0 ? { variable: keyValues(collection.variables) } : {}),
    ...(auth ? { auth } : {}),
    ...(event ? { event } : {})
  }

  return `${JSON.stringify(doc, null, 2)}\n`
}

function prependHeaders(
  items: PmItem[],
  headers: { key: string; value: string; disabled?: boolean }[]
): void {
  for (const item of items) {
    if (Array.isArray(item.item)) {
      prependHeaders(item.item, headers)
      continue
    }
    if (!item.request || typeof item.request === 'string') continue

    const existing = Array.isArray(item.request.header) ? item.request.header : []
    const existingNames = new Set(existing.map((h) => h.key?.toLowerCase()))
    // The request's own header wins if both define the same name.
    item.request.header = [
      ...headers.filter((h) => !existingNames.has(h.key.toLowerCase())),
      ...existing
    ]
  }
}

export function exportEnvironment(env: Environment): string {
  const doc: PmEnvironment = {
    id: randomUUID(),
    name: env.name,
    values: env.values.map((value) => ({
      key: value.name,
      value: value.value,
      enabled: value.enabled,
      type: value.secret ? 'secret' : 'default'
    })),
    _postman_variable_scope: 'environment'
  }
  return `${JSON.stringify(doc, null, 2)}\n`
}
