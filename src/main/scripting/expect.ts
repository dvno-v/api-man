/** A small assertion helper, shaped like the chai subset Postman scripts use. */

export class AssertionError extends Error {}

function show(value: unknown): string {
  if (typeof value === 'string') return JSON.stringify(value)
  if (value === undefined) return 'undefined'
  try {
    const text = JSON.stringify(value)
    return text.length > 200 ? `${text.slice(0, 200)}…` : text
  } catch {
    return String(value)
  }
}

function deepEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false
  if (Array.isArray(a) !== Array.isArray(b)) return false

  const aKeys = Object.keys(a as object)
  const bKeys = Object.keys(b as object)
  if (aKeys.length !== bKeys.length) return false

  return aKeys.every(
    (key) =>
      Object.hasOwn(b as object, key) &&
      deepEqual((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key])
  )
}

export interface Assertion {
  readonly to: Assertion
  readonly be: Assertion
  readonly been: Assertion
  readonly is: Assertion
  readonly that: Assertion
  readonly and: Assertion
  readonly have: Assertion
  readonly with: Assertion
  readonly a: Assertion
  readonly an: Assertion
  readonly not: Assertion
  equal(expected: unknown): Assertion
  eql(expected: unknown): Assertion
  above(n: number): Assertion
  below(n: number): Assertion
  oneOf(list: unknown[]): Assertion
  include(needle: unknown): Assertion
  match(re: RegExp): Assertion
  property(name: string, value?: unknown): Assertion
  readonly ok: Assertion
  readonly true: Assertion
  readonly false: Assertion
  readonly null: Assertion
  readonly undefined: Assertion
  readonly empty: Assertion
  lengthOf(n: number): Assertion
  type(name: string): Assertion
}

export function expect(actual: unknown): Assertion {
  return build(actual, false)
}

function build(actual: unknown, negated: boolean): Assertion {
  const check = (passed: boolean, message: string): Assertion => {
    if (passed === negated) {
      throw new AssertionError(
        negated ? `expected ${show(actual)} not ${message}` : `expected ${show(actual)} ${message}`
      )
    }
    return self
  }

  const self = {
    equal: (expected: unknown) => check(Object.is(actual, expected), `to equal ${show(expected)}`),
    eql: (expected: unknown) => check(deepEqual(actual, expected), `to deeply equal ${show(expected)}`),
    above: (n: number) => check(Number(actual) > n, `to be above ${n}`),
    below: (n: number) => check(Number(actual) < n, `to be below ${n}`),
    oneOf: (list: unknown[]) =>
      check(list.some((item) => deepEqual(actual, item)), `to be one of ${show(list)}`),
    include: (needle: unknown) => {
      if (typeof actual === 'string') {
        return check(actual.includes(String(needle)), `to include ${show(needle)}`)
      }
      if (Array.isArray(actual)) {
        return check(actual.some((item) => deepEqual(item, needle)), `to include ${show(needle)}`)
      }
      return check(false, `to include ${show(needle)} (not a string or array)`)
    },
    match: (re: RegExp) => check(re.test(String(actual)), `to match ${re}`),
    property: (name: string, value?: unknown) => {
      const has = typeof actual === 'object' && actual !== null && name in (actual as object)
      const got = has ? (actual as Record<string, unknown>)[name] : undefined

      if (value !== undefined) {
        return check(has && deepEqual(got, value), `to have property ${show(name)} of ${show(value)}`)
      }

      check(has, `to have property ${show(name)}`)
      // chai narrows the subject to the property, so `.and.equal(v)` tests the
      // value rather than the object it came from. A negated assertion has no
      // value to narrow to, so it keeps the original subject.
      return negated ? self : build(got, false)
    },
    lengthOf: (n: number) => {
      const length = (actual as { length?: number })?.length
      return check(length === n, `to have length ${n} (got ${show(length)})`)
    },
    type: (name: string) => check(typeof actual === name, `to be a ${name}`),

    get ok() {
      return check(Boolean(actual), 'to be truthy')
    },
    get true() {
      return check(actual === true, 'to be true')
    },
    get false() {
      return check(actual === false, 'to be false')
    },
    get null() {
      return check(actual === null, 'to be null')
    },
    get undefined() {
      return check(actual === undefined, 'to be undefined')
    },
    get empty() {
      const length =
        typeof actual === 'string' || Array.isArray(actual)
          ? (actual as { length: number }).length
          : Object.keys((actual ?? {}) as object).length
      return check(length === 0, 'to be empty')
    },

    get not(): Assertion {
      return build(actual, !negated)
    },

    // Language chains: they read well and change nothing.
    get to() {
      return self
    },
    get be() {
      return self
    },
    get been() {
      return self
    },
    get is() {
      return self
    },
    get that() {
      return self
    },
    get and() {
      return self
    },
    get have() {
      return self
    },
    get with() {
      return self
    },
    get a() {
      return self
    },
    get an() {
      return self
    }
  } as Assertion

  return self
}
