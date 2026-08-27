/**
 * Display rules for response bodies. These guard the case that took the window
 * down: a large, minified, single-line payload handed to the editor with
 * highlighting and soft-wrap on.
 */
import { describe, expect, it } from 'vitest'
import { viewBody } from '../src/renderer/src/components/body-view.js'

const json = JSON.stringify({ a: 1, b: [1, 2, 3] })

describe('small bodies', () => {
  it('pretty-prints and highlights JSON', () => {
    const view = viewBody(json, 'application/json', false)
    expect(view.language).toBe('json')
    expect(view.text).toContain('\n  "a": 1')
    expect(view.wrap).toBe(true)
    expect(view.notice).toBeUndefined()
  })

  it('detects JSON with no content type', () => {
    expect(viewBody(json, undefined, false).language).toBe('json')
  })

  it('leaves invalid JSON alone instead of throwing', () => {
    const broken = '{"a": '
    const view = viewBody(broken, 'application/json', false)
    expect(view.text).toBe(broken)
  })

  it('highlights html as xml', () => {
    expect(viewBody('<p>hi</p>', 'text/html', false).language).toBe('xml')
  })

  it('raw mode shows the bytes verbatim, unhighlighted', () => {
    const view = viewBody(json, 'application/json', true)
    expect(view.text).toBe(json)
    expect(view.language).toBe('text')
  })
})

describe('a minified single-line page, the case that crashed', () => {
  // Roughly google.com: ~90 KB with no newline in it.
  const html = `<!doctype html><html>${'<div class="x">y</div>'.repeat(4000)}</html>`

  it('is big enough to be worth guarding', () => {
    expect(html.length).toBeGreaterThan(80_000)
    expect(html.includes('\n')).toBe(false)
  })

  it('turns off soft wrap, which is what stalls the editor', () => {
    expect(viewBody(html, 'text/html', false).wrap).toBe(false)
  })

  it('drops syntax highlighting, since one huge line cannot be parsed cheaply', () => {
    expect(viewBody(html, 'text/html', false).language).toBe('text')
    expect(viewBody(html, 'text/html', false).notice).toMatch(/Long lines/)
  })

  it('still shows the whole body', () => {
    expect(viewBody(html, 'text/html', false).text).toHaveLength(html.length)
  })
})

describe('size limits', () => {
  it('keeps wrap on for a large body made of short lines', () => {
    const lines = `${'a'.repeat(80)}\n`.repeat(6000)
    expect(lines.length).toBeGreaterThan(400_000)
    expect(viewBody(lines, 'text/plain', false).wrap).toBe(true)
  })

  it('truncates a body beyond the render limit and says so', () => {
    const huge = 'x'.repeat(6_000_000)
    const view = viewBody(huge, 'text/plain', false)
    expect(view.text.length).toBeLessThan(huge.length)
    expect(view.notice).toMatch(/Showing the first/)
  })

  it('does not attempt to pretty-print enormous JSON', () => {
    const huge = `[${'1,'.repeat(1_200_000)}1]`
    expect(huge.length).toBeGreaterThan(2_000_000)
    const view = viewBody(huge, 'application/json', false)
    expect(view.language).toBe('text')
  })

  it('re-wraps after pretty-printing turns one long line into many', () => {
    // A single-line JSON array well past the long-line threshold.
    const oneLine = JSON.stringify(Array.from({ length: 2000 }, (_, i) => `item-${i}`))
    expect(oneLine.includes('\n')).toBe(false)
    expect(oneLine.length).toBeGreaterThan(5_000)

    const view = viewBody(oneLine, 'application/json', false)
    // Indenting it produces short lines, so highlighting and wrap come back.
    expect(view.language).toBe('json')
    expect(view.wrap).toBe(true)
  })
})
