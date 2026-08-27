/**
 * The full send pipeline: build → pre-request script → network → post-response
 * script and assertions.
 *
 * Variables set by a pre-request script are visible to the build step, so a
 * script that fetches a token can put it straight into `{{token}}`.
 */
import { randomUUID } from 'node:crypto'
import type {
  Collection,
  ExecResult,
  RequestNode,
  RequestSettings,
  TestResult,
  VariableScopes
} from '@shared/types.js'
import { flatten } from '@shared/template.js'
import { buildRequest } from './build.js'
import { execute } from './engine.js'
import { runPostScript, runPreScript } from '../scripting/sandbox.js'

export interface RunContext {
  collection: Collection
  scopes: VariableScopes
  settings: RequestSettings
  signal?: AbortSignal
}

/** Merges script-set variables into the runtime scope, in place. */
function absorb(scopes: VariableScopes, vars: Record<string, string>): void {
  for (const [name, value] of Object.entries(vars)) scopes.runtime[name] = value
}

export async function runRequest(
  request: RequestNode,
  context: RunContext
): Promise<ExecResult> {
  const { collection, scopes, settings, signal } = context
  const tests: TestResult[] = []
  const consoleLines: ExecResult['console'] = []

  // Pre-request script first: it may set the variables the URL depends on.
  const preScript = request.scripts.pre ?? collection.scripts.pre ?? ''
  if (preScript.trim()) {
    const pre = await runPreScript(preScript, scopes)
    absorb(scopes, pre.runtimeVars)
    tests.push(...pre.tests)
    consoleLines.push(...pre.console)
    if (pre.error) {
      return {
        requestId: request.id,
        tests,
        console: consoleLines,
        error: `Pre-request script failed: ${pre.error}`
      }
    }
  }

  let sent
  try {
    sent = buildRequest(request, collection, flatten(scopes), {
      multipartBoundary: `----apiman${randomUUID().replace(/-/g, '')}`
    })
  } catch (err) {
    return { requestId: request.id, tests, console: consoleLines, error: (err as Error).message }
  }

  let response
  try {
    response = await execute(sent, settings, signal)
  } catch (err) {
    return {
      requestId: request.id,
      sent,
      tests,
      console: consoleLines,
      error: (err as Error).message
    }
  }

  const postScript = request.scripts.post ?? collection.scripts.post ?? ''
  if (postScript.trim() || request.asserts.length) {
    const post = await runPostScript(postScript, request.asserts, scopes, sent, response)
    absorb(scopes, post.runtimeVars)
    tests.push(...post.tests)
    consoleLines.push(...post.console)
    if (post.error) {
      return {
        requestId: request.id,
        sent,
        response,
        tests,
        console: consoleLines,
        error: `Post-response script failed: ${post.error}`
      }
    }
  }

  return { requestId: request.id, sent, response, tests, console: consoleLines }
}

export interface RunSummary {
  results: ExecResult[]
  passed: number
  failed: number
  errored: number
  durationMs: number
}

/**
 * Runs many requests in order, sharing one runtime scope so a login request can
 * hand a token to everything after it.
 */
export async function runSequence(
  requests: RequestNode[],
  context: RunContext,
  onResult?: (result: ExecResult) => void
): Promise<RunSummary> {
  const startedAt = performance.now()
  const results: ExecResult[] = []
  let passed = 0
  let failed = 0
  let errored = 0

  for (const request of requests) {
    if (context.signal?.aborted) break

    const result = await runRequest(request, context)
    results.push(result)
    onResult?.(result)

    if (result.error) errored++
    passed += result.tests.filter((t) => t.passed).length
    failed += result.tests.filter((t) => !t.passed).length
  }

  return { results, passed, failed, errored, durationMs: performance.now() - startedAt }
}
