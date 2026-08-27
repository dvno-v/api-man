/**
 * Watches a collection directory so edits made outside the app — an editor
 * save, a `git pull`, a branch switch — show up without a manual refresh.
 *
 * Events are debounced because a single save often produces several, and a
 * checkout produces a burst.
 */
import { watch, type FSWatcher } from 'node:fs'
import { BrowserWindow } from 'electron'
import { CHANNELS } from '@shared/ipc.js'

const DEBOUNCE_MS = 250

const watchers = new Map<string, FSWatcher>()
const timers = new Map<string, NodeJS.Timeout>()

function notify(rootDir: string): void {
  clearTimeout(timers.get(rootDir))
  timers.set(
    rootDir,
    setTimeout(() => {
      timers.delete(rootDir)
      for (const window of BrowserWindow.getAllWindows()) {
        window.webContents.send(CHANNELS.treeChanged, rootDir)
      }
    }, DEBOUNCE_MS)
  )
}

export function watchWorkspace(rootDir: string): void {
  if (watchers.has(rootDir)) return

  try {
    const watcher = watch(rootDir, { recursive: true }, (_event, filename) => {
      // Ignore churn from editors and VCS internals.
      if (filename && /(^|[/\\])(\.git|node_modules)([/\\]|$)|~$|\.swp$/.test(filename)) return
      notify(rootDir)
    })
    watcher.on('error', () => stopWatching(rootDir))
    watchers.set(rootDir, watcher)
  } catch {
    // Recursive watching is unavailable on some filesystems; the app still
    // works, it just needs the manual refresh button.
  }
}

export function stopWatching(rootDir: string): void {
  watchers.get(rootDir)?.close()
  watchers.delete(rootDir)
  clearTimeout(timers.get(rootDir))
  timers.delete(rootDir)
}

export function stopAllWatchers(): void {
  for (const rootDir of [...watchers.keys()]) stopWatching(rootDir)
}
