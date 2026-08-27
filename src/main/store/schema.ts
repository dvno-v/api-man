/**
 * Conversion between the in-memory model and the YAML that lands on disk.
 *
 * Everything here is pure so the file format can be tested without touching a
 * filesystem. Two shapes are accepted for key/value blocks:
 *
 *   headers:                     headers:
 *     Accept: application/json     - name: Accept
 *                                    value: application/json
 *                                    enabled: true
 *
 * The map form is written whenever it is lossless (every row enabled, no
 * duplicate names, no secrets) because it diffs far better in review.
 */
import { parse, stringify } from 'yaml'
import type {
  Auth,
  Body,
  Collection,
  Environment,
  HttpMethod,
  KeyValue,
  RequestNode,
  Scripts
} from '@shared/types.js'
import { HTTP_METHODS } from '@shared/types.js'

type Raw = Record<string, unknown>

function asString(value: unknown, fallback = ''): string {
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  return fallback
}

/** Accepts both the map form and the list form; always yields the list form. */
export function parseKeyValues(input: unknown): KeyValue[] {
  if (!input) return []

  if (Array.isArray(input)) {
    return input.flatMap((row): KeyValue[] => {
      if (typeof row !== 'object' || row === null) return []
      const r = row as Raw
      const name = asString(r.name ?? r.key)
      if (!name) return []
      return [
        {
          name,
          value: asString(r.value),
          enabled: r.enabled !== false && r.disabled !== true,
          ...(r.secret === true ? { secret: true } : {})
        }
      ]
    })
  }

  if (typeof input === 'object') {
    return Object.entries(input as Raw).map(([name, value]) => ({
      name,
      value: asString(value),
      enabled: true
    }))
  }

  return []
}

/** Picks the map form when it loses nothing, otherwise the list form. */
export function serializeKeyValues(rows: KeyValue[]): unknown {
  const kept = rows.filter((r) => r.name !== '')
  if (kept.length === 0) return undefined

  const names = new Set(kept.map((r) => r.name))
  const lossless =
    names.size === kept.length && kept.every((r) => r.enabled && !r.secret)

  if (lossless) {
    return Object.fromEntries(kept.map((r) => [r.name, r.value]))
  }
  return kept.map((r) => ({
    name: r.name,
    value: r.value,
    ...(r.enabled ? {} : { enabled: false }),
    ...(r.secret ? { secret: true } : {})
  }))
}

export function parseAuth(input: unknown): Auth {
  if (!input || typeof input !== 'object') return { type: 'none' }
  const r = input as Raw
  const type = asString(r.type, 'none') as Auth['type']
  const auth: Auth = { type }
  if (r.token !== undefined) auth.token = asString(r.token)
  if (r.username !== undefined) auth.username = asString(r.username)
  if (r.password !== undefined) auth.password = asString(r.password)
  if (r.key !== undefined) auth.key = asString(r.key)
  if (r.value !== undefined) auth.value = asString(r.value)
  if (r.placement === 'query' || r.placement === 'header') auth.placement = r.placement
  return auth
}

function serializeAuth(auth: Auth): unknown {
  if (!auth || auth.type === 'none') return undefined
  const out: Raw = { type: auth.type }
  for (const field of ['token', 'username', 'password', 'key', 'value', 'placement'] as const) {
    const value = auth[field]
    if (value !== undefined && value !== '') out[field] = value
  }
  return out
}

export function parseBody(input: unknown): Body {
  if (!input) return { type: 'none' }
  if (typeof input === 'string') return { type: 'text', text: input }
  if (typeof input !== 'object') return { type: 'none' }

  const r = input as Raw
  const type = asString(r.type, 'none') as Body['type']
  const body: Body = { type }
  if (r.text !== undefined) body.text = asString(r.text)
  if (r.fields !== undefined) body.fields = parseKeyValues(r.fields)
  return body
}

function serializeBody(body: Body): unknown {
  if (!body || body.type === 'none') return undefined
  const out: Raw = { type: body.type }
  if (body.text) out.text = body.text
  if (body.fields?.length) out.fields = serializeKeyValues(body.fields)
  return out
}

function parseScripts(input: unknown): Scripts {
  if (!input || typeof input !== 'object') return {}
  const r = input as Raw
  const scripts: Scripts = {}
  if (r.pre) scripts.pre = asString(r.pre)
  if (r.post) scripts.post = asString(r.post)
  return scripts
}

function serializeScripts(scripts: Scripts): unknown {
  if (!scripts?.pre && !scripts?.post) return undefined
  const out: Raw = {}
  if (scripts.pre) out.pre = scripts.pre
  if (scripts.post) out.post = scripts.post
  return out
}

function parseMethod(input: unknown): HttpMethod {
  const value = asString(input, 'GET').toUpperCase() as HttpMethod
  return HTTP_METHODS.includes(value) ? value : 'GET'
}

function parseAsserts(input: unknown): string[] {
  if (Array.isArray(input)) return input.map((v) => asString(v)).filter(Boolean)
  if (typeof input === 'string') {
    return input
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean)
  }
  return []
}

/** Builds a request from one YAML document. `id` and `filePath` come from the caller. */
export function requestFromYaml(
  text: string,
  filePath: string,
  fallbackName: string
): RequestNode {
  const raw = (parse(text) ?? {}) as Raw
  return {
    kind: 'request',
    id: filePath,
    filePath,
    name: asString(raw.name, fallbackName),
    method: parseMethod(raw.method),
    url: asString(raw.url),
    params: parseKeyValues(raw.params ?? raw.query),
    headers: parseKeyValues(raw.headers),
    body: parseBody(raw.body),
    auth: parseAuth(raw.auth),
    scripts: parseScripts(raw.scripts),
    asserts: parseAsserts(raw.asserts ?? raw.tests),
    seq: typeof raw.seq === 'number' ? raw.seq : 0,
    ...(raw.docs ? { docs: asString(raw.docs) } : {})
  }
}

/** Key order here is the on-disk field order; keep it stable for clean diffs. */
export function requestToYaml(request: RequestNode): string {
  const doc: Raw = {
    name: request.name,
    seq: request.seq,
    method: request.method,
    url: request.url
  }
  const params = serializeKeyValues(request.params)
  if (params) doc.params = params
  const headers = serializeKeyValues(request.headers)
  if (headers) doc.headers = headers
  const body = serializeBody(request.body)
  if (body) doc.body = body
  const auth = serializeAuth(request.auth)
  if (auth) doc.auth = auth
  const scripts = serializeScripts(request.scripts)
  if (scripts) doc.scripts = scripts
  if (request.asserts.length) doc.asserts = request.asserts
  if (request.docs) doc.docs = request.docs

  return stringify(doc, { lineWidth: 0, blockQuote: 'literal' })
}

export type CollectionMeta = Pick<
  Collection,
  'name' | 'headers' | 'auth' | 'variables' | 'scripts'
>

export function collectionMetaFromYaml(text: string, fallbackName: string): CollectionMeta {
  const raw = (parse(text) ?? {}) as Raw
  return {
    name: asString(raw.name, fallbackName),
    headers: parseKeyValues(raw.headers),
    auth: parseAuth(raw.auth),
    variables: parseKeyValues(raw.variables ?? raw.vars),
    scripts: parseScripts(raw.scripts)
  }
}

export function collectionMetaToYaml(meta: CollectionMeta): string {
  const doc: Raw = { name: meta.name }
  const variables = serializeKeyValues(meta.variables)
  if (variables) doc.variables = variables
  const headers = serializeKeyValues(meta.headers)
  if (headers) doc.headers = headers
  const auth = serializeAuth(meta.auth)
  if (auth) doc.auth = auth
  const scripts = serializeScripts(meta.scripts)
  if (scripts) doc.scripts = scripts
  return stringify(doc, { lineWidth: 0, blockQuote: 'literal' })
}

export function environmentFromYaml(
  text: string,
  filePath: string,
  fallbackName: string,
  local: boolean
): Environment {
  const raw = (parse(text) ?? {}) as Raw
  return {
    name: asString(raw.name, fallbackName),
    filePath,
    values: parseKeyValues(raw.values ?? raw.variables ?? raw.vars),
    local
  }
}

export function environmentToYaml(env: Environment): string {
  const doc: Raw = { name: env.name }
  const values = serializeKeyValues(env.values)
  if (values) doc.values = values
  return stringify(doc, { lineWidth: 0, blockQuote: 'literal' })
}
