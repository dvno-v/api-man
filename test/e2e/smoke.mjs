#!/usr/bin/env node
/**
 * End-to-end smoke test.
 *
 * Launches the built app against a stub API and a throwaway collection, then
 * drives the real UI over the DevTools protocol: open a request, send it,
 * check the response, the assertions, what went on the wire, and a folder run.
 *
 *   npm run build && npm run test:e2e
 *
 * Needs a display. Set APIMAN_E2E_SHOTS=<dir> to keep screenshots of each step.
 */
import { spawn } from 'node:child_process'
import { promises as fs } from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import electronPath from 'electron'
import { clickByText, connect, findPage, waitFor } from './cdp.mjs'
import { seedWorkspace, startApi } from './fixture.mjs'

const PORT = 9333
const shotDir = process.env.APIMAN_E2E_SHOTS

const GREEN = '[32m'
const RED = '[31m'
const RESET = '[0m'

const checks = []
let failures = 0

function check(label, actual, expected) {
  const pass = typeof expected === 'function' ? expected(actual) : actual === expected
  checks.push({ label, pass, actual })
  if (!pass) failures++
  console.log(`${pass ? GREEN + '✓' : RED + '✗'}${RESET} ${label}`)
  if (!pass) console.log(`    got: ${JSON.stringify(actual)}`)
}

async function shot(cdp, name) {
  if (!shotDir) return
  await fs.mkdir(shotDir, { recursive: true })
  await cdp.screenshot(path.join(shotDir, `${name}.png`))
}

/**
 * Types into a React-controlled input.
 *
 * Setting `.value` directly does not notify React, so the native setter is
 * called and an input event dispatched — the same path a real keystroke takes.
 */
function setDialogText(cdp, text) {
  return setInputValue(cdp, '.dialog-input', text)
}

/** Sends a real key event through the input pipeline, modifiers and all. */
async function pressKey(cdp, key, code, keyCode, modifiers) {
  for (const type of ['keyDown', 'keyUp']) {
    await cdp.send('Input.dispatchKeyEvent', {
      type,
      key,
      code,
      windowsVirtualKeyCode: keyCode,
      modifiers
    })
  }
}

/** Sets a React-controlled input the way a keystroke would. */
function setInputValue(cdp, selector, text) {
  return cdp.evaluate(`(() => {
    const input = document.querySelector(${JSON.stringify(selector)})
    if (!input) throw new Error('no input matching ' + ${JSON.stringify(selector)})
    const setter = Object.getOwnPropertyDescriptor(
      window.HTMLInputElement.prototype, 'value'
    ).set
    setter.call(input, ${JSON.stringify(text)})
    input.dispatchEvent(new Event('input', { bubbles: true }))
    return input.value
  })()`)
}

/** Synthesises a pointer drag on a splitter, as a real mouse would. */
async function dragSplitter(cdp, selector, dx, dy) {
  await cdp.evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)})
    if (!el) throw new Error('no splitter matching ' + ${JSON.stringify(selector)})
    const box = el.getBoundingClientRect()
    const x = box.left + box.width / 2
    const y = box.top + box.height / 2
    const opts = { bubbles: true, pointerId: 1, clientX: x, clientY: y }

    // pointer capture needs a real element target, so stub it out.
    el.setPointerCapture = () => {}
    el.releasePointerCapture = () => {}

    el.dispatchEvent(new PointerEvent('pointerdown', opts))
    el.dispatchEvent(new PointerEvent('pointermove', {
      ...opts, clientX: x + ${dx}, clientY: y + ${dy}
    }))
    el.dispatchEvent(new PointerEvent('pointerup', {
      ...opts, clientX: x + ${dx}, clientY: y + ${dy}
    }))
    return true
  })()`)
}

const api = await startApi()
const baseUrl = `http://127.0.0.1:${api.port}`
const workspace = await seedWorkspace(baseUrl)

const app = spawn(
  electronPath,
  [
    '.',
    `--user-data-dir=${workspace.userData}`,
    `--remote-debugging-port=${PORT}`,
    '--no-sandbox'
  ],
  { stdio: ['ignore', 'pipe', 'pipe'] }
)

const appLog = []
app.stdout.on('data', (d) => appLog.push(String(d)))
app.stderr.on('data', (d) => appLog.push(String(d)))

let cdp
try {
  const page = await findPage(PORT)
  cdp = await connect(page.webSocketDebuggerUrl)

  // The tree renders once the workspace has loaded from disk.
  await waitFor(cdp, `document.querySelectorAll('.tree-row.request').length === 4`, {
    label: 'collection tree to load'
  })
  check(
    'collection name is shown in the top bar',
    await cdp.evaluate(`document.querySelector('.chip-label')?.textContent ?? ''`),
    'E2E API'
  )
  check(
    'environment selected',
    await cdp.evaluate(`document.querySelector('.env-select')?.value`),
    'local'
  )
  await shot(cdp, '01-loaded')

  // --- send a request -------------------------------------------------
  await cdp.evaluate(clickByText('.tree-row.request', 'List Users'))
  await waitFor(cdp, `!!document.querySelector('.url-input')`, { label: 'request editor' })

  check(
    'url keeps its variables unexpanded in the editor',
    await cdp.evaluate(`document.querySelector('.url-input').value`),
    '{{baseUrl}}/{{apiVersion}}/users'
  )
  check(
    'no undefined-variable warning',
    await cdp.evaluate(`!!document.querySelector('.warning-strip')`),
    false
  )

  await cdp.evaluate(`document.querySelector('.primary-button').click()`)
  await waitFor(cdp, `!!document.querySelector('.status')`, { label: 'a response' })

  check(
    'status is 200',
    await cdp.evaluate(`document.querySelector('.status').textContent`),
    '200 OK'
  )
  check(
    'all assertions passed',
    await cdp.evaluate(`document.querySelector('.tests-badge')?.textContent`),
    '3/3 passed'
  )
  check(
    'response body rendered',
    await cdp.evaluate(`document.querySelector('.response-pane .cm-content')?.textContent ?? ''`),
    (v) => v.includes('Grace Hopper') && v.includes('"total": 2')
  )
  await shot(cdp, '02-response')

  // --- assertions -----------------------------------------------------
  await cdp.evaluate(clickByText('.response-pane .tab', 'Tests'))
  await waitFor(cdp, `document.querySelectorAll('.test-list li').length > 0`, {
    label: 'test list'
  })

  const tests = await cdp.evaluate(
    `[...document.querySelectorAll('.test-list li')].map((n) => n.textContent.trim())`
  )
  check('post-response script test ran', tests, (v) =>
    v.some((t) => t.includes('first user has an id'))
  )
  check('declarative asserts ran', tests, (v) => v.some((t) => t.includes('res.code === 200')))
  check('every test passed', tests, (v) => v.every((t) => t.startsWith('✓')))
  await shot(cdp, '03-tests')

  // --- what actually went on the wire ---------------------------------
  await cdp.evaluate(clickByText('.response-pane .tab', 'Sent'))
  await waitFor(cdp, `!!document.querySelector('.sent-line')`, { label: 'sent view' })

  check(
    'variables were interpolated into the url',
    await cdp.evaluate(`document.querySelector('.sent-line').textContent`),
    `GET ${baseUrl}/v1/users?limit=2`
  )

  const sentHeaders = await cdp.evaluate(
    `[...document.querySelectorAll('.sent-view .headers-table tr')].map((r) => r.textContent.trim())`
  )
  check('bearer auth applied from the environment', sentHeaders, (v) =>
    v.some((h) => h.includes('Bearer e2e-token'))
  )
  check('collection-wide header merged in', sentHeaders, (v) =>
    v.some((h) => h.includes('api-man'))
  )
  await shot(cdp, '04-sent')

  // --- run the whole collection ---------------------------------------
  await cdp.evaluate(`document.querySelector('[title="Run every request"]').click(); true`)
  await waitFor(cdp, `!!document.querySelector('.toast')`, { label: 'run summary' })

  const summary = await cdp.evaluate(`document.querySelector('.toast').textContent`)
  check('ran every request', summary, (v) => v.includes('4 requests'))
  check('nothing failed', summary, (v) => v.includes('0 failed'))
  await shot(cdp, '05-run-all')

  // --- a large, minified, single-line response ---------------------------
  // This shape (a real site's homepage) used to lock the response viewer up.
  await cdp.evaluate(clickByText('.tree-row.request', 'Huge Page'))
  await cdp.evaluate(`document.querySelector('.primary-button').click()`)
  await waitFor(cdp, `document.querySelector('.status')?.textContent === '200 OK'`, {
    label: 'the large response',
    timeoutMs: 20_000
  })
  // The pane keeps whichever tab was last selected, so ask for Body explicitly.
  await cdp.evaluate(clickByText('.response-pane .tab', 'Body'))
  await waitFor(cdp, `!!document.querySelector('.response-pane .cm-content')`, {
    label: 'the body view'
  })

  check(
    'large response reports its size',
    await cdp.evaluate(`document.querySelector('.response-head').textContent`),
    (v) => /8[0-9]\.\d KB|9[0-9]\.\d KB/.test(v)
  )
  check(
    'viewer explains why it stripped highlighting',
    await cdp.evaluate(`document.querySelector('.body-notice')?.textContent ?? ''`),
    (v) => v.includes('Long lines')
  )
  check(
    'soft wrap is off, so the editor never measures the whole line',
    await cdp.evaluate(
      `!!document.querySelector('.response-pane .cm-content') &&
       getComputedStyle(document.querySelector('.response-pane .cm-content')).whiteSpace !== 'pre-wrap'`
    ),
    true
  )
  // The window must still be responsive afterwards.
  check(
    'the UI is still alive after rendering it',
    await cdp.evaluate(`document.querySelectorAll('.tree-row.request').length`),
    4
  )
  await shot(cdp, '06-huge-response')

  // --- a gzipped response -----------------------------------------------
  await cdp.evaluate(clickByText('.tree-row.request', 'Gzipped'))
  await cdp.evaluate(`document.querySelector('.primary-button').click()`)
  await waitFor(cdp, `document.querySelector('.status')?.textContent === '200 OK'`, {
    label: 'the compressed response'
  })
  await cdp.evaluate(clickByText('.response-pane .tab', 'Body'))
  await waitFor(cdp, `!!document.querySelector('.response-pane .cm-content')`, {
    label: 'the body view'
  })
  check(
    'gzipped body is decoded, not shown as binary noise',
    await cdp.evaluate(`document.querySelector('.response-pane .cm-content')?.textContent ?? ''`),
    (v) => v.includes('"compressed"') && v.includes('Grace Hopper')
  )
  check(
    'assertions run against the decoded body',
    await cdp.evaluate(`document.querySelector('.tests-badge')?.textContent ?? ''`),
    '1/1 passed'
  )
  await shot(cdp, '07-gzipped')

  // --- theme and layout -------------------------------------------------
  const initialTheme = await cdp.evaluate(
    `document.documentElement.getAttribute('data-theme') ?? 'system'`
  )
  await cdp.evaluate(`document.querySelector('[aria-label^="Theme:"]').click(); true`)
  check(
    'theme toggle changes the theme',
    await cdp.evaluate(`document.documentElement.getAttribute('data-theme') ?? 'system'`),
    (v) => v !== initialTheme
  )
  check(
    'both themes define a background, so neither renders bare',
    await cdp.evaluate(
      `getComputedStyle(document.body).backgroundColor`
    ),
    (v) => v !== '' && v !== 'rgba(0, 0, 0, 0)'
  )

  // Drag the sidebar splitter and confirm the pane actually resizes.
  const widthBefore = await cdp.evaluate(`document.querySelector('.sidebar').offsetWidth`)
  await dragSplitter(cdp, '.splitter-vertical', 60, 0)
  const widthAfter = await cdp.evaluate(`document.querySelector('.sidebar').offsetWidth`)
  check('sidebar is resizable', widthAfter, (v) => v > widthBefore + 30)

  check(
    'the new width is remembered',
    await cdp.evaluate(`Number(localStorage.getItem('apiman.sidebarWidth'))`),
    (v) => Math.abs(v - widthAfter) <= 2
  )

  // Put it back so the later screenshots stay comparable.
  await cdp.evaluate(`document.querySelector('.splitter-vertical').dispatchEvent(
    new MouseEvent('dblclick', { bubbles: true })
  ); true`)

  // --- command palette --------------------------------------------------
  await pressKey(cdp, 'k', 'KeyK', 75, 2)
  await waitFor(cdp, `!!document.querySelector('.palette')`, { label: 'the command palette' })
  check(
    'palette lists requests and actions',
    await cdp.evaluate(`document.querySelectorAll('.palette-list li').length`),
    (v) => v >= 4
  )

  await setInputValue(cdp, '.palette-input input', 'gzip')
  check(
    'fuzzy search narrows to one request',
    await cdp.evaluate(`[...document.querySelectorAll('.palette-label')].map((n) => n.textContent)`),
    (v) => v.length === 1 && v[0] === 'Gzipped'
  )
  await shot(cdp, '08-palette')

  await pressKey(cdp, 'Enter', 'Enter', 13, 0)
  await waitFor(cdp, `!document.querySelector('.palette')`, { label: 'the palette to close' })
  check(
    'selecting from the palette opens that request',
    await cdp.evaluate(`document.querySelector('.name-input')?.value`),
    'Gzipped'
  )

  // --- layout toggle ----------------------------------------------------
  check(
    'panes start side by side',
    await cdp.evaluate(`!!document.querySelector('.panes-columns')`),
    true
  )
  await cdp.evaluate(`document.querySelector('[aria-label="Toggle layout"]').click(); true`)
  await waitFor(cdp, `!!document.querySelector('.panes-rows')`, { label: 'the stacked layout' })
  check(
    'layout toggle stacks the panes',
    await cdp.evaluate(`!!document.querySelector('.panes-rows')`),
    true
  )
  await cdp.evaluate(`document.querySelector('[aria-label="Toggle layout"]').click(); true`)
  await waitFor(cdp, `!!document.querySelector('.panes-columns')`, { label: 'side-by-side again' })

  // --- creating things --------------------------------------------------
  // These go through the in-app dialog: Electron has no window.prompt, so a
  // regression here means the buttons silently do nothing.
  await cdp.evaluate(clickByText('.sidebar-toolbar .tool-button', 'Request'))
  await waitFor(cdp, `!!document.querySelector('.dialog-input')`, {
    label: 'the new-request dialog'
  })
  check(
    'new-request dialog is prefilled',
    await cdp.evaluate(`document.querySelector('.dialog-input').value`),
    'New Request'
  )

  await setDialogText(cdp, 'Delete User')
  await cdp.evaluate(clickByText('.dialog-buttons button', 'Create'))
  await waitFor(cdp, `document.querySelectorAll('.tree-row.request').length === 5`, {
    label: 'the new request to appear in the tree'
  })
  check(
    'request was created and opened',
    await cdp.evaluate(`document.querySelector('.name-input')?.value`),
    'Delete User'
  )
  check(
    'request file was written to disk',
    await fs
      .readFile(path.join(workspace.collection, 'delete-user.yaml'), 'utf8')
      .catch(() => ''),
    (v) => v.includes('name: Delete User')
  )
  await shot(cdp, '09-created-request')

  await cdp.evaluate(clickByText('.sidebar-toolbar .tool-button', 'Folder'))
  await waitFor(cdp, `!!document.querySelector('.dialog-input')`, {
    label: 'the new-folder dialog'
  })
  await setDialogText(cdp, 'Admin')
  await cdp.evaluate(clickByText('.dialog-buttons button', 'Create'))
  await waitFor(cdp, `document.querySelectorAll('.tree-row.folder').length === 2`, {
    label: 'the new folder to appear in the tree'
  })
  check(
    'folder directory was created',
    await fs
      .stat(path.join(workspace.collection, 'admin'))
      .then((st) => st.isDirectory())
      .catch(() => false),
    true
  )
  await shot(cdp, '10-created-folder')

  // Escape must back out without creating anything.
  await cdp.evaluate(clickByText('.sidebar-toolbar .tool-button', 'Folder'))
  await waitFor(cdp, `!!document.querySelector('.dialog-input')`, { label: 'a dialog' })
  await cdp.send('Input.dispatchKeyEvent', {
    type: 'keyDown',
    key: 'Escape',
    code: 'Escape',
    windowsVirtualKeyCode: 27
  })
  await waitFor(cdp, `!document.querySelector('.dialog-input')`, { label: 'the dialog to close' })
  check(
    'cancelling creates nothing',
    await cdp.evaluate(`document.querySelectorAll('.tree-row.folder').length`),
    2
  )

  // --- deleting ---------------------------------------------------------
  await cdp.evaluate(
    `(() => {
      const row = [...document.querySelectorAll('.tree-row.request')]
        .find((n) => n.textContent.includes('Delete User'))
      row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 120, clientY: 300 }))
      return true
    })()`
  )
  await waitFor(cdp, `!!document.querySelector('.context-menu')`, { label: 'the context menu' })
  check(
    'right-click offers the expected actions',
    await cdp.evaluate(
      `[...document.querySelectorAll('.context-item')].map((n) => n.textContent.trim())`
    ),
    (v) => v.includes('Rename') && v.includes('Delete request')
  )
  await cdp.evaluate(clickByText('.context-item', 'Delete request'))
  await waitFor(cdp, `!!document.querySelector('.dialog')`, { label: 'the delete confirmation' })
  check(
    'delete asks before destroying anything',
    await cdp.evaluate(`document.querySelector('.dialog-title').textContent`),
    'Delete request'
  )

  await cdp.evaluate(clickByText('.dialog-buttons button', 'Delete'))
  await waitFor(cdp, `document.querySelectorAll('.tree-row.request').length === 4`, {
    label: 'the request to disappear'
  })
  check(
    'request file was removed from disk',
    await fs
      .access(path.join(workspace.collection, 'delete-user.yaml'))
      .then(() => true)
      .catch(() => false),
    false
  )
  await shot(cdp, '11-deleted')
} catch (err) {
  failures++
  console.error(`\n${RED}FAILED${RESET} ${err.message}`)
  if (cdp) await shot(cdp, 'failure').catch(() => {})
  if (appLog.length) console.error(`\n--- app output ---\n${appLog.join('').slice(-2000)}`)
} finally {
  cdp?.close()
  // Electron keeps writing to its user-data dir until it is really gone, so
  // wait for the exit before removing the workspace or cleanup can race it.
  const exited = new Promise((resolve) => app.once('exit', resolve))
  app.kill()
  await Promise.race([exited, new Promise((r) => setTimeout(r, 5000))])
  api.close()
  await fs.rm(workspace.root, { recursive: true, force: true }).catch(() => {})
}

console.log(`\n${checks.length - failures}/${checks.length} checks passed`)
process.exit(failures > 0 ? 1 : 0)
