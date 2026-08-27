/**
 * Turns a stored request into exactly what goes on the wire.
 *
 * Pure by design: no network, no clock, no filesystem. Everything that decides
 * the final URL, headers, and body is here so it can be tested directly and
 * shown to the user as a "what will be sent" preview.
 */
import type { Auth, Collection, KeyValue, RequestNode, SentRequest } from '@shared/types.js'
import { interpolate, resolve } from '@shared/template.js'

function enabled(rows: KeyValue[]): KeyValue[] {
  return rows.filter((r) => r.enabled && r.name.trim() !== '')
}

function resolveRows(rows: KeyValue[], vars: Record<string, string>): KeyValue[] {
  return enabled(rows).map((r) => ({
    ...r,
    name: interpolate(r.name, vars),
    value: interpolate(r.value, vars)
  }))
}

/** Headers are case-insensitive; later writes to the same name replace earlier ones. */
class HeaderBag {
  private map = new Map<string, { name: string; value: string }>()

  set(name: string, value: string): void {
    this.map.set(name.toLowerCase(), { name, value })
  }

  has(name: string): boolean {
    return this.map.has(name.toLowerCase())
  }

  toObject(): Record<string, string> {
    return Object.fromEntries([...this.map.values()].map((h) => [h.name, h.value]))
  }
}

const CONTENT_TYPES: Record<string, string> = {
  json: 'application/json',
  xml: 'application/xml',
  text: 'text/plain',
  urlencoded: 'application/x-www-form-urlencoded'
}

/** Walks `inherit` up to the collection. An unresolved inherit means no auth. */
export function effectiveAuth(request: RequestNode, collection: Collection): Auth {
  if (request.auth.type === 'inherit') {
    return collection.auth.type === 'inherit' ? { type: 'none' } : collection.auth
  }
  return request.auth
}

function applyAuth(
  auth: Auth,
  headers: HeaderBag,
  query: URLSearchParams,
  vars: Record<string, string>
): void {
  const v = (value: string | undefined): string => interpolate(value ?? '', vars)

  switch (auth.type) {
    case 'bearer': {
      const token = v(auth.token)
      if (token) headers.set('Authorization', `Bearer ${token}`)
      break
    }
    case 'basic': {
      const pair = `${v(auth.username)}:${v(auth.password)}`
      headers.set('Authorization', `Basic ${Buffer.from(pair, 'utf8').toString('base64')}`)
      break
    }
    case 'apikey': {
      const key = v(auth.key)
      const value = v(auth.value)
      if (!key) break
      if (auth.placement === 'query') query.set(key, value)
      else headers.set(key, value)
      break
    }
    default:
      break
  }
}

export class BuildError extends Error {}

/** Multipart bodies need a boundary; the caller supplies one so this stays pure. */
export interface BuildOptions {
  multipartBoundary?: string
}

function buildBody(
  request: RequestNode,
  headers: HeaderBag,
  vars: Record<string, string>,
  options: BuildOptions
): string | undefined {
  const { body } = request

  switch (body.type) {
    case 'none':
      return undefined

    case 'json':
    case 'xml':
    case 'text': {
      const text = interpolate(body.text ?? '', vars)
      if (!text) return undefined
      const contentType = CONTENT_TYPES[body.type]
      if (contentType && !headers.has('content-type')) headers.set('Content-Type', contentType)
      return text
    }

    case 'urlencoded': {
      const params = new URLSearchParams()
      for (const field of resolveRows(body.fields ?? [], vars)) {
        params.append(field.name, field.value)
      }
      if (!headers.has('content-type')) {
        headers.set('Content-Type', CONTENT_TYPES.urlencoded as string)
      }
      return params.toString()
    }

    case 'form': {
      const boundary = options.multipartBoundary ?? 'api-man-boundary'
      const parts = resolveRows(body.fields ?? [], vars).map(
        (field) =>
          `--${boundary}\r\n` +
          `Content-Disposition: form-data; name="${field.name}"\r\n\r\n` +
          `${field.value}\r\n`
      )
      if (!headers.has('content-type')) {
        headers.set('Content-Type', `multipart/form-data; boundary=${boundary}`)
      }
      return `${parts.join('')}--${boundary}--\r\n`
    }

    default:
      return undefined
  }
}

/**
 * Resolves variables, merges collection-level headers and auth, and assembles
 * the final URL and body.
 *
 * Precedence, lowest to highest: collection headers, request headers, auth.
 * Auth wins last so a bearer token is never shadowed by a stale header row.
 */
export function buildRequest(
  request: RequestNode,
  collection: Collection,
  vars: Record<string, string>,
  options: BuildOptions = {}
): SentRequest {
  const resolved = resolve(request.url, vars)
  const rawUrl = resolved.text.trim()
  if (!rawUrl) throw new BuildError('Request has no URL')

  // `new URL` happily percent-encodes a leftover `{{name}}` into the host, which
  // would send the request somewhere meaningless. Refuse instead.
  if (resolved.missing.length > 0) {
    const names = resolved.missing.map((name) => `{{${name}}}`).join(', ')
    throw new BuildError(`URL has unresolved variable${resolved.missing.length > 1 ? 's' : ''}: ${names}`)
  }

  const withScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(rawUrl) ? rawUrl : `https://${rawUrl}`

  let url: URL
  try {
    url = new URL(withScheme)
  } catch {
    throw new BuildError(`Not a valid URL: ${rawUrl}`)
  }

  for (const param of resolveRows(request.params, vars)) {
    url.searchParams.append(param.name, param.value)
  }

  const headers = new HeaderBag()
  for (const header of resolveRows(collection.headers, vars)) headers.set(header.name, header.value)
  for (const header of resolveRows(request.headers, vars)) headers.set(header.name, header.value)

  applyAuth(effectiveAuth(request, collection), headers, url.searchParams, vars)

  const body = buildBody(request, headers, vars, options)

  if (!headers.has('accept')) headers.set('Accept', '*/*')

  return {
    method: request.method,
    url: url.toString(),
    headers: headers.toObject(),
    ...(body === undefined ? {} : { body })
  }
}
