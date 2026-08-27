/**
 * Pre-request and post-response scripting.
 *
 * Scripts run in a `node:vm` context with a hand-built global object: no
 * `require`, no `process`, no filesystem. That is a guardrail against mistakes,
 * not a security boundary — `vm` is escapable, so the trust model is the same
 * as Postman's or Bruno's: you are running code you or your team wrote. Treat an
 * imported third-party collection's scripts as you would any other code you run.
 */
import vm from 'node:vm'
import type {
  ConsoleLine,
  HttpResponse,
  SentRequest,
  TestResult,
  VariableScopes
} from '@shared/types.js'
import { AssertionError, expect } from './expect.js'

/** Scripts are cut off here so an accidental `while (true)` cannot wedge the app. */
const SCRIPT_TIMEOUT_MS = 5_000

export interface ScriptOutcome {
  tests: TestResult[]
  console: ConsoleLine[]
  /** Variables the script set, to be folded back into the runtime scope. */
  runtimeVars: Record<string, string>
  /** Set only when the script itself threw. */
  error?: string
}

interface BuildContextArgs {
  scopes: VariableScopes
  runtimeVars: Record<string, string>
  tests: TestResult[]
  lines: ConsoleLine[]
  sent?: SentRequest
  response?: HttpResponse
}

function preview(value: unknown): string {
  if (typeof value === 'string') return value
  try {
    return JSON.stringify(value, null, 2) ?? String(value)
  } catch {
    return String(value)
  }
}

function makeConsole(lines: ConsoleLine[]): Record<string, (...args: unknown[]) => void> {
  const write =
    (level: ConsoleLine['level']) =>
    (...args: unknown[]): void => {
      lines.push({ level, text: args.map(preview).join(' ') })
    }
  return { log: write('log'), info: write('log'), warn: write('warn'), error: write('error') }
}

function responseApi(response: HttpResponse | undefined): unknown {
  if (!response) return undefined

  const headers = Object.fromEntries(
    Object.entries(response.headers).map(([name, value]) => [name.toLowerCase(), value])
  )

  return {
    code: response.status,
    status: response.statusText,
    responseTime: Math.round(response.timing.totalMs),
    responseSize: response.bodySize,
    text: () => response.body,
    json: () => {
      try {
        return JSON.parse(response.body)
      } catch (err) {
        throw new Error(`Response body is not JSON: ${(err as Error).message}`)
      }
    },
    headers: {
      get: (name: string) => headers[name.toLowerCase()],
      has: (name: string) => name.toLowerCase() in headers,
      all: () => ({ ...response.headers })
    },
    to: responseAssertions(response, headers)
  }
}

/**
 * `pm.response.to.*`, including the property-style `to.be.ok` that Postman
 * scripts use as a bare expression — so it must assert on access, not on call.
 */
function responseAssertions(
  response: HttpResponse,
  headers: Record<string, string>
): unknown {
  const successful = response.status >= 200 && response.status < 300

  const have = {
    status: (expected: number | string) => {
      const ok =
        typeof expected === 'number'
          ? response.status === expected
          : response.statusText === expected
      if (!ok) {
        throw new AssertionError(
          `expected status ${expected}, got ${response.status} ${response.statusText}`
        )
      }
    },
    header: (name: string, value?: string) => {
      const actual = headers[name.toLowerCase()]
      if (actual === undefined) throw new AssertionError(`expected header ${name} to be present`)
      if (value !== undefined && actual !== value) {
        throw new AssertionError(`expected header ${name} to be ${value}, got ${actual}`)
      }
    },
    body: (expected?: string) => {
      if (expected !== undefined && response.body !== expected) {
        throw new AssertionError('response body did not match')
      }
      if (expected === undefined && response.body === '') {
        throw new AssertionError('expected a response body, got an empty one')
      }
    },
    jsonBody: () => {
      try {
        JSON.parse(response.body)
      } catch {
        throw new AssertionError('expected the response body to be JSON')
      }
    }
  }

  const be = {
    get ok() {
      if (!successful) {
        throw new AssertionError(
          `expected a 2xx response, got ${response.status} ${response.statusText}`
        )
      }
      return true
    },
    get success() {
      return be.ok
    },
    get error() {
      if (response.status < 400) {
        throw new AssertionError(`expected an error response, got ${response.status}`)
      }
      return true
    },
    get accepted() {
      return statusIs(response, 202)
    },
    get badRequest() {
      return statusIs(response, 400)
    },
    get unauthorized() {
      return statusIs(response, 401)
    },
    get forbidden() {
      return statusIs(response, 403)
    },
    get notFound() {
      return statusIs(response, 404)
    },
    get rateLimited() {
      return statusIs(response, 429)
    },
    get serverError() {
      if (response.status < 500) {
        throw new AssertionError(`expected a 5xx response, got ${response.status}`)
      }
      return true
    }
  }

  return { have, be, get not() { return { be: negate(be), have: negate(have) } } }
}

function statusIs(response: HttpResponse, expected: number): boolean {
  if (response.status !== expected) {
    throw new AssertionError(`expected status ${expected}, got ${response.status}`)
  }
  return true
}

/** Inverts a bag of assertions: each member now passes only if it would throw. */
function negate(source: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = {}

  for (const key of Object.keys(source)) {
    const descriptor = Object.getOwnPropertyDescriptor(source, key)

    if (descriptor?.get) {
      Object.defineProperty(out, key, {
        get: () => {
          try {
            descriptor.get?.call(source)
          } catch {
            return true
          }
          throw new AssertionError(`expected the response not to be ${key}`)
        },
        enumerable: true
      })
      continue
    }

    out[key] = (...args: unknown[]): boolean => {
      try {
        ;(source[key] as (...a: unknown[]) => unknown)(...args)
      } catch {
        return true
      }
      throw new AssertionError(`expected the response not to have ${key}`)
    }
  }

  return out
}

function buildContext(args: BuildContextArgs): vm.Context {
  const { scopes, runtimeVars, tests, lines, sent, response } = args

  const readVar = (name: string): string | undefined =>
    runtimeVars[name] ?? scopes.runtime[name] ?? scopes.environment[name] ?? scopes.collection[name]

  const varStore = (backing: Record<string, string>): unknown => ({
    get: (name: string) => backing[name] ?? readVar(name),
    set: (name: string, value: unknown) => {
      runtimeVars[name] = String(value)
    },
    has: (name: string) => readVar(name) !== undefined,
    unset: (name: string) => {
      runtimeVars[name] = ''
    },
    toObject: () => ({ ...backing })
  })

  const test = (name: string, fn: () => void): void => {
    try {
      fn()
      tests.push({ name, passed: true })
    } catch (err) {
      tests.push({ name, passed: false, error: (err as Error).message })
    }
  }

  const pm = {
    test,
    expect,
    environment: varStore(scopes.environment),
    collectionVariables: varStore(scopes.collection),
    variables: varStore({ ...scopes.collection, ...scopes.environment, ...scopes.runtime }),
    globals: varStore(scopes.runtime),
    request: sent
      ? { method: sent.method, url: sent.url, headers: { ...sent.headers }, body: sent.body }
      : undefined,
    response: responseApi(response)
  }

  const context: Record<string, unknown> = {
    pm,
    // `am` is the native name; `pm` stays so imported Postman scripts run unchanged.
    am: pm,
    expect,
    console: makeConsole(lines),
    // Response shorthand, also what `asserts:` expressions are evaluated against.
    res: pm.response,
    req: pm.request,
    setTimeout: undefined,
    setInterval: undefined,
    require: undefined,
    process: undefined,
    JSON,
    Math,
    Date,
    URL,
    URLSearchParams,
    TextEncoder,
    TextDecoder,
    Buffer,
    atob,
    btoa,
    crypto
  }

  return vm.createContext(context)
}

async function run(
  code: string,
  context: vm.Context,
  label: string
): Promise<string | undefined> {
  try {
    const script = new vm.Script(`(async () => {\n${code}\n})()`, { filename: label })
    await script.runInContext(context, { timeout: SCRIPT_TIMEOUT_MS })
    return undefined
  } catch (err) {
    return (err as Error).message
  }
}

export async function runPreScript(
  code: string,
  scopes: VariableScopes,
  sent?: SentRequest
): Promise<ScriptOutcome> {
  const tests: TestResult[] = []
  const lines: ConsoleLine[] = []
  const runtimeVars: Record<string, string> = {}

  if (!code.trim()) return { tests, console: lines, runtimeVars }

  const context = buildContext({ scopes, runtimeVars, tests, lines, ...(sent ? { sent } : {}) })
  const error = await run(code, context, 'pre-request.js')

  return { tests, console: lines, runtimeVars, ...(error ? { error } : {}) }
}

export async function runPostScript(
  code: string,
  asserts: string[],
  scopes: VariableScopes,
  sent: SentRequest,
  response: HttpResponse
): Promise<ScriptOutcome> {
  const tests: TestResult[] = []
  const lines: ConsoleLine[] = []
  const runtimeVars: Record<string, string> = {}

  const context = buildContext({ scopes, runtimeVars, tests, lines, sent, response })

  let error: string | undefined
  if (code.trim()) {
    error = await run(code, context, 'post-response.js')
  }

  // Declarative `asserts:` lines run after the script, so they can rely on
  // anything the script set up.
  for (const expression of asserts) {
    try {
      const value = vm.runInContext(`(${expression})`, context, { timeout: SCRIPT_TIMEOUT_MS })
      // An expression that returns nothing counts as a pass; it asserted by throwing or not.
      const passed = value === undefined || Boolean(value)
      tests.push({
        name: expression,
        passed,
        ...(passed ? {} : { error: `expression is falsy` })
      })
    } catch (err) {
      tests.push({ name: expression, passed: false, error: (err as Error).message })
    }
  }

  return { tests, console: lines, runtimeVars, ...(error ? { error } : {}) }
}
