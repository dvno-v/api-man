/**
 * How a response body is displayed.
 *
 * Pure and separate from the component so the limits can be tested directly —
 * they exist to stop a large payload taking the window down, which is not
 * something you want to discover by hand.
 */

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / 1024 / 1024).toFixed(2)} MB`
}

/**
 * Limits that keep a big response from taking the window down with it.
 *
 * A minified page is often one enormous line. Handing that to a syntax
 * highlighter with soft-wrap on makes the editor measure the whole line before
 * it can draw anything, which locks up the renderer — google.com alone is ~90 KB
 * on a single line. Past these thresholds the body is shown as plain,
 * unwrapped, unhighlighted text instead.
 */
const MAX_PRETTY_BYTES = 2_000_000
const MAX_HIGHLIGHT_BYTES = 300_000
const MAX_RENDER_BYTES = 5_000_000
const MAX_LINE_LENGTH = 5_000

function longestLine(text: string): number {
  let longest = 0
  let start = 0
  for (;;) {
    const next = text.indexOf('\n', start)
    if (next === -1) return Math.max(longest, text.length - start)
    longest = Math.max(longest, next - start)
    start = next + 1
  }
}

export interface BodyView {
  text: string
  language: 'json' | 'xml' | 'text'
  wrap: boolean
  /** Set when the body was cut short, with the reason to show the user. */
  notice?: string
}

/**
 * Decides how to display a response body: pretty-printed and highlighted when
 * that is cheap, progressively plainer as the payload grows.
 */
export function viewBody(body: string, contentType: string | undefined, raw: boolean): BodyView {
  const type = contentType ?? ''
  const bytes = body.length

  const tooBigToRender = bytes > MAX_RENDER_BYTES
  const text = tooBigToRender ? body.slice(0, MAX_RENDER_BYTES) : body

  const notice = tooBigToRender
    ? `Showing the first ${formatSize(MAX_RENDER_BYTES)} of ${formatSize(bytes)}.`
    : undefined

  // Long lines are the expensive case, so they decide whether to wrap — and
  // a document too pathological to wrap is also too pathological to parse, so
  // highlighting goes with it regardless of overall size.
  const wrap = longestLine(text) <= MAX_LINE_LENGTH
  const highlight = bytes <= MAX_HIGHLIGHT_BYTES && wrap

  const plain = (extra?: string): BodyView => ({
    text,
    language: 'text',
    wrap,
    ...(notice || extra ? { notice: [notice, extra].filter(Boolean).join(' ') } : {})
  })

  if (raw) return plain()

  const bigNotice = highlight
    ? undefined
    : wrap
      ? `Syntax highlighting is off above ${formatSize(MAX_HIGHLIGHT_BYTES)}.`
      : 'Long lines: syntax highlighting and soft wrap are off to keep this responsive.'

  if (/json/.test(type) || /^\s*[[{]/.test(text)) {
    if (bytes > MAX_PRETTY_BYTES) return plain(bigNotice)
    try {
      const pretty = JSON.stringify(JSON.parse(text), null, 2)
      // Indenting usually turns one long line into many short ones, so the
      // wrap and highlight decisions are made again on the formatted text.
      const prettyWraps = longestLine(pretty) <= MAX_LINE_LENGTH
      const prettyHighlight = bytes <= MAX_HIGHLIGHT_BYTES && prettyWraps
      const prettyNotice = prettyHighlight
        ? undefined
        : `Syntax highlighting is off above ${formatSize(MAX_HIGHLIGHT_BYTES)}.`

      return {
        text: pretty,
        language: prettyHighlight ? 'json' : 'text',
        wrap: prettyWraps,
        ...(notice || prettyNotice
          ? { notice: [notice, prettyNotice].filter(Boolean).join(' ') }
          : {})
      }
    } catch {
      // Not actually JSON despite the hint: fall through and show it verbatim.
    }
  }

  if (/xml|html/.test(type)) {
    return {
      text,
      language: highlight ? 'xml' : 'text',
      wrap,
      ...(notice || bigNotice ? { notice: [notice, bigNotice].filter(Boolean).join(' ') } : {})
    }
  }

  return plain(bigNotice)
}
