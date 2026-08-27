/** A minimal Chrome DevTools Protocol client, enough to drive the app. */

let nextId = 0

/** Polls until Electron's debugger exposes a page target. */
export async function findPage(port, timeoutMs = 15_000) {
  const deadline = Date.now() + timeoutMs

  while (Date.now() < deadline) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json()
      const page = targets.find((t) => t.type === 'page' && t.webSocketDebuggerUrl)
      if (page) return page
    } catch {
      // The debugger is not listening yet; keep waiting.
    }
    await sleep(200)
  }
  throw new Error(`No CDP page target after ${timeoutMs} ms — did the window fail to open?`)
}

export function connect(url) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url)
    const pending = new Map()

    socket.onmessage = (event) => {
      const message = JSON.parse(event.data)
      const waiter = pending.get(message.id)
      if (!waiter) return
      pending.delete(message.id)
      if (message.error) waiter.reject(new Error(JSON.stringify(message.error)))
      else waiter.resolve(message.result)
    }

    socket.onerror = () => reject(new Error('CDP socket error'))

    socket.onopen = () => {
      const send = (method, params = {}) =>
        new Promise((res, rej) => {
          const id = ++nextId
          pending.set(id, { resolve: res, reject: rej })
          socket.send(JSON.stringify({ id, method, params }))
        })

      resolve({
        send,

        /** Evaluates an expression in the page and returns its value. */
        async evaluate(expression) {
          const result = await send('Runtime.evaluate', {
            expression,
            awaitPromise: true,
            returnByValue: true
          })
          if (result.exceptionDetails) {
            throw new Error(
              result.exceptionDetails.exception?.description ??
                result.exceptionDetails.text ??
                'evaluate threw'
            )
          }
          return result.result.value
        },

        async screenshot(file) {
          const { data } = await send('Page.captureScreenshot', { format: 'png' })
          const { writeFile } = await import('node:fs/promises')
          await writeFile(file, Buffer.from(data, 'base64'))
        },

        close: () => socket.close()
      })
    }
  })
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

/**
 * Waits for `check` to return a truthy value, polling the page.
 * Far more reliable than a fixed sleep when a request is in flight.
 */
export async function waitFor(cdp, expression, { timeoutMs = 10_000, label = expression } = {}) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    const value = await cdp.evaluate(expression)
    if (value) return value
    await sleep(100)
  }
  throw new Error(`Timed out waiting for: ${label}`)
}

/** Clicks the first element matching `selector` whose text contains `text`. */
export function clickByText(selector, text) {
  return `(() => {
    const el = [...document.querySelectorAll(${JSON.stringify(selector)})]
      .find((n) => n.textContent.trim().includes(${JSON.stringify(text)}))
    if (!el) throw new Error('No ' + ${JSON.stringify(selector)} + ' containing ' + ${JSON.stringify(text)})
    el.click()
    return true
  })()`
}
