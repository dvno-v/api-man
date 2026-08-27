/**
 * Reads a Postman Collection v2.0/v2.1 export into our model.
 *
 * Conversion is lossy in places Postman is vague and we are not — every drop is
 * recorded in `warnings` rather than silently swallowed, so an import always
 * says what it could not carry across.
 */
import type {
  Auth,
  Body,
  Collection,
  Environment,
  FolderNode,
  HttpMethod,
  KeyValue,
  RequestNode,
  Scripts,
  TreeNode
} from '@shared/types.js'
import { HTTP_METHODS } from '@shared/types.js'
import type {
  PmAuth,
  PmBody,
  PmCollection,
  PmEnvironment,
  PmEvent,
  PmItem,
  PmKeyValue,
  PmRequest,
  PmUrl
} from './types.js'

export class ImportError extends Error {}

export interface ImportResult {
  /** `rootDir` and file paths are placeholders; the caller assigns real ones. */
  collection: Collection
  warnings: string[]
  requestCount: number
}

function text(value: string | { content?: string } | undefined): string {
  if (typeof value === 'string') return value
  return value?.content ?? ''
}

function keyValues(rows: PmKeyValue[] | undefined): KeyValue[] {
  if (!Array.isArray(rows)) return []
  return rows.flatMap((row): KeyValue[] => {
    const name = row.key?.trim()
    if (!name) return []
    return [
      {
        name,
        value: row.value ?? '',
        // Collections say `disabled: true`; environments say `enabled: false`.
        enabled: row.disabled !== true && row.enabled !== false,
        ...(row.type === 'secret' ? { secret: true } : {})
      }
    ]
  })
}

/** Postman stores a URL either as a raw string or as exploded parts. */
export function urlToString(url: PmUrl | string | undefined): string {
  if (!url) return ''
  // The query is extracted into `params` separately, so it must be stripped
  // here — leaving it in both places would send every parameter twice.
  if (typeof url === 'string') return stripQuery(url)
  if (url.raw) return stripQuery(url.raw)

  const host = Array.isArray(url.host) ? url.host.join('.') : (url.host ?? '')
  const path = Array.isArray(url.path) ? url.path.join('/') : (url.path ?? '')
  const scheme = url.protocol ? `${url.protocol}://` : ''
  const port = url.port ? `:${url.port}` : ''
  const slash = path && !path.startsWith('/') ? '/' : ''

  return `${scheme}${host}${port}${slash}${path}`
}

/** Query params live in `url.query`, or inline in `url.raw` for older exports. */
function queryParams(url: PmUrl | string | undefined): KeyValue[] {
  if (!url) return []

  if (typeof url === 'string') return paramsFromRaw(url)
  if (Array.isArray(url.query) && url.query.length > 0) return keyValues(url.query)
  if (url.raw) return paramsFromRaw(url.raw)
  return []
}

function stripQuery(raw: string): string {
  const queryStart = raw.indexOf('?')
  return queryStart === -1 ? raw : raw.slice(0, queryStart)
}

function paramsFromRaw(raw: string): KeyValue[] {
  const queryStart = raw.indexOf('?')
  if (queryStart === -1) return []

  return raw
    .slice(queryStart + 1)
    .split('&')
    .flatMap((pair): KeyValue[] => {
      if (!pair) return []
      const eq = pair.indexOf('=')
      const name = eq === -1 ? pair : pair.slice(0, eq)
      const value = eq === -1 ? '' : pair.slice(eq + 1)
      // Left encoded on purpose: `{{var}}` tokens must survive intact.
      return [{ name, value, enabled: true }]
    })
}

function convertAuth(auth: PmAuth | undefined, warnings: string[], where: string): Auth {
  if (!auth?.type) return { type: 'inherit' }

  const field = (rows: PmKeyValue[] | undefined, key: string): string =>
    rows?.find((r) => r.key === key)?.value ?? ''

  switch (auth.type) {
    case 'bearer':
      return { type: 'bearer', token: field(auth.bearer, 'token') }
    case 'basic':
      return {
        type: 'basic',
        username: field(auth.basic, 'username'),
        password: field(auth.basic, 'password')
      }
    case 'apikey': {
      const placement = field(auth.apikey, 'in') === 'query' ? 'query' : 'header'
      return {
        type: 'apikey',
        key: field(auth.apikey, 'key'),
        value: field(auth.apikey, 'value'),
        placement
      }
    }
    case 'noauth':
      return { type: 'none' }
    default:
      warnings.push(`${where}: auth type "${auth.type}" is not supported; set to none.`)
      return { type: 'none' }
  }
}

function convertBody(body: PmBody | undefined, warnings: string[], where: string): Body {
  if (!body?.mode) return { type: 'none' }

  switch (body.mode) {
    case 'raw': {
      const language = body.options?.raw?.language
      const type: Body['type'] =
        language === 'json' ? 'json' : language === 'xml' ? 'xml' : 'text'
      return { type, text: body.raw ?? '' }
    }
    case 'urlencoded':
      return { type: 'urlencoded', fields: keyValues(body.urlencoded) }
    case 'formdata': {
      const fileFields = (body.formdata ?? []).filter((f) => f.type === 'file')
      if (fileFields.length > 0) {
        warnings.push(
          `${where}: ${fileFields.length} file upload field(s) imported as empty text fields.`
        )
      }
      return { type: 'form', fields: keyValues(body.formdata) }
    }
    case 'graphql': {
      const payload = {
        query: body.graphql?.query ?? '',
        ...(body.graphql?.variables ? { variables: safeJson(body.graphql.variables) } : {})
      }
      return { type: 'json', text: JSON.stringify(payload, null, 2) }
    }
    case 'file':
      warnings.push(`${where}: binary file body dropped; re-attach the file after import.`)
      return { type: 'none' }
    default:
      warnings.push(`${where}: body mode "${body.mode}" is not supported; body dropped.`)
      return { type: 'none' }
  }
}

function safeJson(input: string): unknown {
  try {
    return JSON.parse(input)
  } catch {
    return input
  }
}

function convertScripts(events: PmEvent[] | undefined): Scripts {
  const scripts: Scripts = {}
  for (const event of events ?? []) {
    const exec = event.script?.exec
    const code = Array.isArray(exec) ? exec.join('\n') : (exec ?? '')
    if (!code.trim()) continue
    if (event.listen === 'prerequest') scripts.pre = code
    if (event.listen === 'test') scripts.post = code
  }
  return scripts
}

function convertMethod(method: string | undefined, warnings: string[], where: string): HttpMethod {
  const upper = (method ?? 'GET').toUpperCase() as HttpMethod
  if (HTTP_METHODS.includes(upper)) return upper
  warnings.push(`${where}: method ${upper} is not supported; imported as GET.`)
  return 'GET'
}

function convertRequest(item: PmItem, seq: number, warnings: string[]): RequestNode {
  const name = item.name?.trim() || 'Untitled Request'

  // A bare string request is the shorthand form: just a URL, method GET.
  const request: PmRequest =
    typeof item.request === 'string' ? { method: 'GET', url: item.request } : (item.request ?? {})

  const headers = typeof request.header === 'string' ? [] : keyValues(request.header)
  if (typeof request.header === 'string') {
    warnings.push(`${name}: raw header string not parsed; headers dropped.`)
  }

  const docs = text(request.description) || text(item.description)

  return {
    kind: 'request',
    id: name,
    filePath: '',
    name,
    method: convertMethod(request.method, warnings, name),
    url: urlToString(request.url),
    params: queryParams(request.url),
    headers,
    body: convertBody(request.body, warnings, name),
    auth: convertAuth(request.auth ?? item.auth, warnings, name),
    scripts: convertScripts(item.event),
    asserts: [],
    seq,
    ...(docs ? { docs } : {})
  }
}

function convertItems(items: PmItem[], warnings: string[]): TreeNode[] {
  return items.map((item, index) => {
    if (Array.isArray(item.item)) {
      const folder: FolderNode = {
        kind: 'folder',
        id: item.name ?? `folder-${index}`,
        name: item.name?.trim() || 'Untitled Folder',
        dirPath: '',
        children: convertItems(item.item, warnings),
        seq: index
      }
      return folder
    }
    return convertRequest(item, index, warnings)
  })
}

function countRequests(nodes: TreeNode[]): number {
  return nodes.reduce(
    (total, node) => total + (node.kind === 'request' ? 1 : countRequests(node.children)),
    0
  )
}

export function importCollection(json: string): ImportResult {
  let parsed: PmCollection
  try {
    parsed = JSON.parse(json) as PmCollection
  } catch (err) {
    throw new ImportError(`Not valid JSON: ${(err as Error).message}`)
  }

  if (!parsed || typeof parsed !== 'object') {
    throw new ImportError('File does not contain a Postman collection.')
  }

  // v1 exports have a top-level `requests` array and no `item`.
  if (!parsed.item && Array.isArray((parsed as { requests?: unknown[] }).requests)) {
    throw new ImportError(
      'This is a Postman v1 collection. Re-export it from Postman as Collection v2.1.'
    )
  }

  if (!Array.isArray(parsed.item)) {
    throw new ImportError('Collection has no `item` array; is this a Postman export?')
  }

  const warnings: string[] = []
  const schema = parsed.info?.schema ?? ''
  if (schema && !/v2\.[01]/.test(schema)) {
    warnings.push(`Unrecognised schema "${schema}"; imported as v2.1 and may be incomplete.`)
  }

  const children = convertItems(parsed.item, warnings)
  const auth = convertAuth(parsed.auth, warnings, 'collection')

  const collection: Collection = {
    id: '',
    rootDir: '',
    name: parsed.info?.name?.trim() || 'Imported Collection',
    children,
    headers: [],
    // A collection-level `inherit` has nothing above it to inherit from.
    auth: auth.type === 'inherit' ? { type: 'none' } : auth,
    variables: keyValues(parsed.variable),
    scripts: convertScripts(parsed.event)
  }

  return { collection, warnings, requestCount: countRequests(children) }
}

export function importEnvironment(json: string): Environment {
  let parsed: PmEnvironment
  try {
    parsed = JSON.parse(json) as PmEnvironment
  } catch (err) {
    throw new ImportError(`Not valid JSON: ${(err as Error).message}`)
  }

  if (!Array.isArray(parsed.values)) {
    throw new ImportError('File has no `values` array; is this a Postman environment export?')
  }

  return {
    name: parsed.name?.trim() || 'Imported',
    filePath: '',
    values: keyValues(parsed.values),
    local: parsed.values.some((v) => v.type === 'secret')
  }
}

/** True when the JSON looks like an environment rather than a collection. */
export function looksLikeEnvironment(json: string): boolean {
  try {
    const parsed = JSON.parse(json) as PmEnvironment & PmCollection
    return !parsed.item && Array.isArray(parsed.values)
  } catch {
    return false
  }
}
