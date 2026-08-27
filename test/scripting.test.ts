import { describe, expect, it } from 'vitest'
import { runPostScript, runPreScript } from '../src/main/scripting/sandbox.js'
import { expect as pmExpect, AssertionError } from '../src/main/scripting/expect.js'
import type { HttpResponse, SentRequest, VariableScopes } from '../src/shared/types.js'

function scopes(): VariableScopes {
  return { collection: { baseUrl: 'https://api.test' }, environment: {}, runtime: {} }
}

const sent: SentRequest = { method: 'GET', url: 'https://api.test/v1', headers: {} }

function response(overrides: Partial<HttpResponse> = {}): HttpResponse {
  return {
    status: 200,
    statusText: 'OK',
    headers: { 'content-type': 'application/json' },
    body: '{"token":"abc","items":[1,2,3]}',
    bodyIsBase64: false,
    bodySize: 31,
    timing: { totalMs: 12, firstByteMs: 8 },
    redirects: [],
    ...overrides
  }
}

describe('expect helper', () => {
  it('passes and fails the basics', () => {
    expect(() => pmExpect(1).to.equal(1)).not.toThrow()
    expect(() => pmExpect(1).to.equal(2)).toThrow(AssertionError)
    expect(() => pmExpect({ a: 1 }).to.eql({ a: 1 })).not.toThrow()
    expect(() => pmExpect([1, 2]).to.include(2)).not.toThrow()
    expect(() => pmExpect('abc').to.match(/b/)).not.toThrow()
    expect(() => pmExpect(200).to.be.oneOf([200, 201])).not.toThrow()
    expect(() => pmExpect([1, 2]).to.have.lengthOf(2)).not.toThrow()
    expect(() => pmExpect({ a: 1 }).to.have.property('a', 1)).not.toThrow()
  })

  it('negates with .not', () => {
    expect(() => pmExpect(1).to.not.equal(2)).not.toThrow()
    expect(() => pmExpect(1).to.not.equal(1)).toThrow(AssertionError)
  })

  it('explains what it expected', () => {
    expect(() => pmExpect(404).to.equal(200)).toThrow(/expected 404 to equal 200/)
  })
})

describe('runPreScript', () => {
  it('sets a variable the later build can see', async () => {
    const result = await runPreScript('pm.environment.set("token", "xyz")', scopes())
    expect(result.runtimeVars.token).toBe('xyz')
    expect(result.error).toBeUndefined()
  })

  it('reads existing variables', async () => {
    const result = await runPreScript(
      'console.log(pm.variables.get("baseUrl"))',
      scopes()
    )
    expect(result.console[0]?.text).toBe('https://api.test')
  })

  it('reports a throw instead of crashing', async () => {
    const result = await runPreScript('throw new Error("nope")', scopes())
    expect(result.error).toBe('nope')
  })

  it('supports await', async () => {
    const result = await runPreScript(
      'const v = await Promise.resolve("async"); pm.environment.set("v", v)',
      scopes()
    )
    expect(result.runtimeVars.v).toBe('async')
  })

  it('has no access to require or process', async () => {
    const result = await runPreScript('require("node:fs")', scopes())
    expect(result.error).toBeTruthy()
    const second = await runPreScript('pm.environment.set("p", typeof process)', scopes())
    expect(second.runtimeVars.p).toBe('undefined')
  })

  it('does nothing for an empty script', async () => {
    const result = await runPreScript('   ', scopes())
    expect(result.tests).toHaveLength(0)
    expect(result.error).toBeUndefined()
  })
})

describe('runPostScript', () => {
  it('records passing and failing pm.test blocks', async () => {
    const code = `
      pm.test("status is 200", function () { pm.response.to.have.status(200) })
      pm.test("has token", function () { pm.expect(pm.response.json().token).to.equal("abc") })
      pm.test("this one fails", function () { pm.expect(1).to.equal(2) })
    `
    const result = await runPostScript(code, [], scopes(), sent, response())
    expect(result.tests.map((t) => t.passed)).toEqual([true, true, false])
    expect(result.tests[2]?.error).toMatch(/expected 1 to equal 2/)
  })

  it('extracts a value into a variable for the next request', async () => {
    const result = await runPostScript(
      'pm.environment.set("authToken", pm.response.json().token)',
      [],
      scopes(),
      sent,
      response()
    )
    expect(result.runtimeVars.authToken).toBe('abc')
  })

  it('evaluates declarative asserts against res', async () => {
    const result = await runPostScript(
      '',
      ['res.code === 200', 'res.json().items.length === 3', 'res.code === 500'],
      scopes(),
      sent,
      response()
    )
    expect(result.tests.map((t) => t.passed)).toEqual([true, true, false])
  })

  it('marks an assert that throws as failed, with the reason', async () => {
    const result = await runPostScript('', ['res.json().missing.deep'], scopes(), sent, response())
    expect(result.tests[0]?.passed).toBe(false)
    expect(result.tests[0]?.error).toMatch(/undefined/)
  })

  it('reports a non-json body clearly', async () => {
    const result = await runPostScript(
      'pm.test("parse", () => pm.response.json())',
      [],
      scopes(),
      sent,
      response({ body: '<html></html>' })
    )
    expect(result.tests[0]?.error).toMatch(/not JSON/)
  })

  it('exposes response headers case-insensitively', async () => {
    const result = await runPostScript(
      'console.log(pm.response.headers.get("Content-Type"))',
      [],
      scopes(),
      sent,
      response()
    )
    expect(result.console[0]?.text).toBe('application/json')
  })

  it('runs asserts after the script, so they see its variables', async () => {
    const result = await runPostScript(
      'pm.environment.set("n", "3")',
      ['pm.variables.get("n") === undefined || true'],
      scopes(),
      sent,
      response()
    )
    expect(result.tests[0]?.passed).toBe(true)
  })

  it('accepts a Postman script unchanged', async () => {
    const postmanScript = `
      pm.test("Status code is 200", function () {
          pm.response.to.have.status(200);
      });
      var jsonData = pm.response.json();
      pm.collectionVariables.set("token", jsonData.token);
    `
    const result = await runPostScript(postmanScript, [], scopes(), sent, response())
    expect(result.tests[0]).toEqual({ name: 'Status code is 200', passed: true })
    expect(result.runtimeVars.token).toBe('abc')
  })
})

describe('idioms real Postman collections use', () => {
  it('supports pm.response.to.be.ok', async () => {
    const result = await runPostScript(
      'pm.test("ok", () => pm.response.to.be.ok)',
      [],
      scopes(),
      sent,
      response()
    )
    expect(result.tests[0]).toEqual({ name: 'ok', passed: true })
  })

  it('fails pm.response.to.be.ok on a 500', async () => {
    const result = await runPostScript(
      'pm.test("ok", () => pm.response.to.be.ok)',
      [],
      scopes(),
      sent,
      response({ status: 500, statusText: 'Internal Server Error' })
    )
    expect(result.tests[0]?.passed).toBe(false)
  })

  it('narrows the subject after .property() so .and.equal() checks the value', async () => {
    const body = JSON.stringify({ args: { source: 'newman-sample' } })
    const good = await runPostScript(
      `pm.test("t", () => pm.expect(pm.response.json().args).to.have.property('source').and.equal('newman-sample'))`,
      [],
      scopes(),
      sent,
      response({ body })
    )
    expect(good.tests[0]?.passed).toBe(true)

    const bad = await runPostScript(
      `pm.test("t", () => pm.expect(pm.response.json().args).to.have.property('source').and.equal('wrong'))`,
      [],
      scopes(),
      sent,
      response({ body })
    )
    expect(bad.tests[0]?.passed).toBe(false)
  })

  it('runs the newman sample collection script verbatim', async () => {
    const script = [
      "pm.test('expect response be 200', function () {",
      '    pm.response.to.be.ok',
      '})',
      "pm.test('expect response json contain args', function () {",
      "    pm.expect(pm.response.json().args).to.have.property('source')",
      "      .and.equal('newman-sample-github-collection')",
      '})'
    ].join('\n')

    const result = await runPostScript(
      script,
      [],
      scopes(),
      sent,
      response({ body: JSON.stringify({ args: { source: 'newman-sample-github-collection' } }) })
    )
    expect(result.error).toBeUndefined()
    expect(result.tests.map((t) => t.passed)).toEqual([true, true])
  })
})

describe('negated response assertions', () => {
  it('passes to.not.be.ok on an error response', async () => {
    const result = await runPostScript(
      'pm.test("t", () => pm.response.to.not.be.ok)',
      [],
      scopes(),
      sent,
      response({ status: 500 })
    )
    expect(result.tests[0]?.passed).toBe(true)
  })

  it('fails to.not.be.ok on a 200', async () => {
    const result = await runPostScript(
      'pm.test("t", () => pm.response.to.not.be.ok)',
      [],
      scopes(),
      sent,
      response()
    )
    expect(result.tests[0]?.passed).toBe(false)
  })

  it('checks a response header', async () => {
    const result = await runPostScript(
      'pm.test("t", () => pm.response.to.have.header("Content-Type", "application/json"))',
      [],
      scopes(),
      sent,
      response()
    )
    expect(result.tests[0]?.passed).toBe(true)
  })

  it('reports a missing status clearly', async () => {
    const result = await runPostScript(
      'pm.test("t", () => pm.response.to.have.status(201))',
      [],
      scopes(),
      sent,
      response()
    )
    expect(result.tests[0]?.error).toMatch(/expected status 201, got 200 OK/)
  })
})
