/**
 * The network layer. Everything that touches a socket lives here.
 *
 * Redirects are followed by hand rather than by undici's interceptor so the
 * full hop chain can be reported back to the user, and so the method/body
 * rewrite on 301/302/303 is explicit instead of implied.
 */
import { promisify } from 'node:util'
import zlib from 'node:zlib'
import { Agent, request as undiciRequest } from 'undici'
import type { HttpResponse, RequestSettings, SentRequest } from '@shared/types.js'

/** Content types safe to hand back as UTF-8 text; anything else becomes base64. */
const TEXTUAL = /^(text\/|application\/(json|xml|javascript|x-www-form-urlencoded|graphql)|.*\+json|.*\+xml)/i

/** Response bodies past this are truncated; the UI cannot usefully show more. */
const MAX_BODY_BYTES = 25 * 1024 * 1024

/**
 * undici applies `headersTimeout`/`bodyTimeout` from the dispatcher, not from
 * per-request options, so a dispatcher is built per (timeout, TLS) pair and
 * reused. The abort signal below is what actually guarantees the deadline; the
 * dispatcher timeouts just let undici tear the socket down promptly.
 */
const agents = new Map<string, Agent>()

function dispatcherFor(settings: RequestSettings): Agent {
  const key = `${settings.timeoutMs}:${settings.validateTls}`
  const existing = agents.get(key)
  if (existing) return existing

  const agent = new Agent({
    headersTimeout: settings.timeoutMs,
    bodyTimeout: settings.timeoutMs,
    ...(settings.validateTls ? {} : { connect: { rejectUnauthorized: false } })
  })
  agents.set(key, agent)
  return agent
}

/** Releases pooled sockets; called when the app is quitting. */
export async function closeConnections(): Promise<void> {
  await Promise.all([...agents.values()].map((agent) => agent.close()))
  agents.clear()
}

export class RequestError extends Error {}

const gunzip = promisify(zlib.gunzip)
const inflate = promisify(zlib.inflate)
const inflateRaw = promisify(zlib.inflateRaw)
const brotli = promisify(zlib.brotliDecompress)

/**
 * Decodes a compressed body.
 *
 * `undici.request` hands back exactly what came off the wire — unlike `fetch`,
 * it does not honour `content-encoding` — so without this a gzipped response
 * would be shown to the user as binary noise.
 */
async function decompress(buffer: Buffer, encoding: string | undefined): Promise<Buffer> {
  if (!encoding) return buffer

  // Proxies can stack encodings ("gzip, br"); unwrap from the outside in.
  const steps = encoding
    .split(',')
    .map((step) => step.trim().toLowerCase())
    .filter((step) => step && step !== 'identity')
    .reverse()

  let out = buffer
  for (const step of steps) {
    try {
      if (step === 'gzip' || step === 'x-gzip') out = await gunzip(out)
      else if (step === 'br') out = await brotli(out)
      else if (step === 'deflate') {
        // Some servers send raw deflate despite the name; try both.
        out = await inflate(out).catch(() => inflateRaw(out))
      } else return out // An encoding we do not know: hand back what we have.
    } catch {
      // Malformed or truncated payload — showing the raw bytes beats failing
      // the whole request over a bad content-encoding header.
      return buffer
    }
  }
  return out
}

function hasHeader(headers: Record<string, string>, name: string): boolean {
  return Object.keys(headers).some((key) => key.toLowerCase() === name)
}

function isTextual(contentType: string | undefined): boolean {
  if (!contentType) return true // No type given: assume text, which is the common case.
  return TEXTUAL.test(contentType)
}

function flattenHeaders(raw: Record<string, string | string[] | undefined>): Record<string, string> {
  const out: Record<string, string> = {}
  for (const [name, value] of Object.entries(raw)) {
    if (value === undefined) continue
    out[name] = Array.isArray(value) ? value.join(', ') : value
  }
  return out
}

/** A 303, or a 301/302 on POST, becomes a bodyless GET — matching browser behaviour. */
function rewriteForRedirect(
  sent: SentRequest,
  status: number,
  location: string
): SentRequest {
  const dropsBody =
    status === 303 || ((status === 301 || status === 302) && sent.method === 'POST')

  const headers = { ...sent.headers }
  if (dropsBody) {
    for (const name of Object.keys(headers)) {
      if (name.toLowerCase() === 'content-type') delete headers[name]
    }
  }

  return {
    method: dropsBody ? 'GET' : sent.method,
    url: location,
    headers,
    ...(dropsBody ? {} : sent.body === undefined ? {} : { body: sent.body })
  }
}

export async function execute(
  sent: SentRequest,
  settings: RequestSettings,
  signal?: AbortSignal
): Promise<HttpResponse> {
  const startedAt = performance.now()
  const redirects: string[] = []

  let current = sent
  let hops = 0

  for (;;) {
    // A fresh deadline per hop, so a redirect chain cannot outlive the budget
    // by restarting the clock; `remaining` keeps the total bounded.
    // AbortSignal.timeout requires an integer delay.
    const remaining = Math.max(1, Math.ceil(settings.timeoutMs - (performance.now() - startedAt)))
    const deadline = AbortSignal.timeout(remaining)
    const abort = signal ? AbortSignal.any([signal, deadline]) : deadline

    let result
    try {
      result = await undiciRequest(current.url, {
        method: current.method as never,
        // Ask for compression only when the caller has not spoken for itself;
        // the decoder above puts the body back to plain bytes either way.
        headers: hasHeader(current.headers, 'accept-encoding')
          ? current.headers
          : { ...current.headers, 'Accept-Encoding': 'gzip, deflate, br' },
        ...(current.body === undefined ? {} : { body: current.body }),
        // undici does not follow redirects unless asked; this loop does it instead.
        dispatcher: dispatcherFor(settings),
        signal: abort
      })
    } catch (err) {
      const cause = err as Error & { code?: string }
      if (deadline.aborted) {
        throw new RequestError(`Timed out after ${settings.timeoutMs} ms waiting for ${safeHost(current.url)}`)
      }
      if (signal?.aborted) throw new RequestError('Request cancelled')
      throw new RequestError(describeNetworkError(cause, current.url))
    }

    const firstByteMs = performance.now() - startedAt
    const headers = flattenHeaders(result.headers)
    const location = headers.location ?? headers.Location

    const isRedirect = result.statusCode >= 300 && result.statusCode < 400 && location
    if (isRedirect && settings.followRedirects) {
      if (hops >= settings.maxRedirects) {
        throw new RequestError(`Too many redirects (stopped after ${hops})`)
      }
      // Drain so the connection can be reused rather than torn down.
      await result.body.dump()

      const next = new URL(location, current.url).toString()
      redirects.push(next)
      current = rewriteForRedirect(current, result.statusCode, next)
      hops++
      continue
    }

    const raw = await readBody(result.body)
    const buffer = await decompress(raw, headers['content-encoding'])
    const contentType = headers['content-type']
    const textual = isTextual(contentType)

    return {
      status: result.statusCode,
      statusText: statusText(result.statusCode),
      headers,
      body: textual ? buffer.toString('utf8') : buffer.toString('base64'),
      bodyIsBase64: !textual,
      bodySize: buffer.byteLength,
      timing: { totalMs: performance.now() - startedAt, firstByteMs },
      redirects
    }
  }
}

async function readBody(body: NodeJS.ReadableStream): Promise<Buffer> {
  const chunks: Buffer[] = []
  let size = 0
  for await (const chunk of body) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk as string)
    size += buf.byteLength
    if (size > MAX_BODY_BYTES) {
      chunks.push(buf.subarray(0, buf.byteLength - (size - MAX_BODY_BYTES)))
      break
    }
    chunks.push(buf)
  }
  return Buffer.concat(chunks)
}

/** Turns undici/Node error codes into something a user can act on. */
function describeNetworkError(err: Error & { code?: string }, url: string): string {
  const host = safeHost(url)
  switch (err.code) {
    case 'ENOTFOUND':
    case 'EAI_AGAIN':
      return `Could not resolve host ${host}`
    case 'ECONNREFUSED':
      return `Connection refused by ${host}`
    case 'ECONNRESET':
      return `Connection reset by ${host}`
    case 'UND_ERR_HEADERS_TIMEOUT':
    case 'UND_ERR_BODY_TIMEOUT':
    case 'UND_ERR_CONNECT_TIMEOUT':
      return `Timed out waiting for ${host}`
    case 'DEPTH_ZERO_SELF_SIGNED_CERT':
    case 'SELF_SIGNED_CERT_IN_CHAIN':
    case 'UNABLE_TO_VERIFY_LEAF_SIGNATURE':
      return `TLS certificate for ${host} is not trusted. Turn off certificate validation in settings to accept it.`
    default:
      if (err.name === 'AbortError') return 'Request cancelled'
      return err.message || `Request to ${host} failed`
  }
}

function safeHost(url: string): string {
  try {
    return new URL(url).host
  } catch {
    return url
  }
}

const STATUS_TEXT: Record<number, string> = {
  200: 'OK',
  201: 'Created',
  202: 'Accepted',
  204: 'No Content',
  301: 'Moved Permanently',
  302: 'Found',
  304: 'Not Modified',
  307: 'Temporary Redirect',
  308: 'Permanent Redirect',
  400: 'Bad Request',
  401: 'Unauthorized',
  403: 'Forbidden',
  404: 'Not Found',
  405: 'Method Not Allowed',
  409: 'Conflict',
  410: 'Gone',
  418: "I'm a Teapot",
  422: 'Unprocessable Entity',
  429: 'Too Many Requests',
  500: 'Internal Server Error',
  502: 'Bad Gateway',
  503: 'Service Unavailable',
  504: 'Gateway Timeout'
}

export function statusText(status: number): string {
  if (STATUS_TEXT[status]) return STATUS_TEXT[status] as string
  if (status >= 500) return 'Server Error'
  if (status >= 400) return 'Client Error'
  if (status >= 300) return 'Redirect'
  if (status >= 200) return 'Success'
  return 'Informational'
}
