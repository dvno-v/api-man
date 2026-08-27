import type { VariableScopes } from './types.js'

const TOKEN = /\{\{\s*([^{}]+?)\s*\}\}/g

/** Dynamic values Postman exposes as `{{$name}}`. Evaluated fresh per use. */
const DYNAMIC: Record<string, () => string> = {
  $guid: () => crypto.randomUUID(),
  $randomUUID: () => crypto.randomUUID(),
  $timestamp: () => String(Math.floor(Date.now() / 1000)),
  $isoTimestamp: () => new Date().toISOString(),
  $randomInt: () => String(Math.floor(Math.random() * 1000))
}

export interface ResolveResult {
  text: string
  /** Names that had no value in any scope. */
  missing: string[]
}

/** Flattens scopes into one lookup: runtime beats environment beats collection. */
export function flatten(scopes: VariableScopes): Record<string, string> {
  return { ...scopes.collection, ...scopes.environment, ...scopes.runtime }
}

/**
 * Replaces `{{name}}` tokens using the given variables.
 *
 * Substitution is applied repeatedly so a variable may reference another
 * (`baseUrl: "{{scheme}}://{{host}}"`), bounded to keep a cycle from hanging.
 */
export function resolve(
  input: string,
  vars: Record<string, string>,
  maxPasses = 5
): ResolveResult {
  const missing = new Set<string>()
  let text = input

  for (let pass = 0; pass < maxPasses; pass++) {
    let changed = false
    text = text.replace(TOKEN, (whole, rawName: string) => {
      const name = rawName.trim()

      const dynamic = DYNAMIC[name]
      if (dynamic) {
        changed = true
        return dynamic()
      }

      const value = vars[name]
      if (value === undefined) {
        missing.add(name)
        return whole
      }
      changed = true
      return value
    })
    if (!changed) break
  }

  // A token still present after the final pass is genuinely unresolvable.
  for (const match of text.matchAll(TOKEN)) {
    const name = match[1]?.trim()
    if (name && !(name in DYNAMIC)) missing.add(name)
  }

  return { text, missing: [...missing] }
}

/** Convenience wrapper that drops the `missing` report. */
export function interpolate(input: string, vars: Record<string, string>): string {
  return resolve(input, vars).text
}

/** Lists the variable names a string references, without resolving them. */
export function referencedNames(input: string): string[] {
  const names = new Set<string>()
  for (const match of input.matchAll(TOKEN)) {
    const name = match[1]?.trim()
    if (name) names.add(name)
  }
  return [...names]
}
