/**
 * Every renderer-to-main call lands here.
 *
 * All traffic goes over one `invoke` channel routed by name, and every handler
 * returns a `Result` rather than throwing, so a failed request or a bad file
 * surfaces as a message in the UI instead of an unhandled rejection.
 */
import { promises as fs } from 'node:fs'
import path from 'node:path'
import { BrowserWindow, dialog, ipcMain, shell } from 'electron'
import { CHANNELS, type InvokeName, type Result } from '@shared/ipc.js'
import type {
  ImportReport,
  LoadedWorkspace,
  RunFolderArgs,
  RunReport,
  SendArgs,
  WorkspaceState
} from '@shared/ipc.js'
import type {
  Collection,
  Environment,
  ExecResult,
  RequestNode,
  RequestSettings,
  TreeNode,
  VariableScopes
} from '@shared/types.js'
import {
  createFolder,
  createRequest,
  deleteNode,
  initCollection,
  loadCollection,
  loadEnvironments,
  mergeLocalEnvironments,
  renameRequest,
  saveCollectionMeta,
  saveEnvironment,
  saveRequest
} from './store/fs-store.js'
import { writeCollection, writeEnvironment } from './store/write-tree.js'
import { importCollection, importEnvironment, looksLikeEnvironment } from './postman/import.js'
import { exportCollection, exportEnvironment } from './postman/export.js'
import { runRequest, runSequence } from './http/runner.js'
import {
  forgetWorkspace,
  loadState,
  rememberWorkspace,
  setActiveDir,
  setActiveEnv,
  setSettings
} from './state.js'
import { watchWorkspace } from './watcher.js'

/**
 * Variables set by scripts, kept per workspace for the life of the session.
 * They deliberately never touch disk: a token pulled from a login response is
 * exactly the thing that must not end up in a committed file.
 */
const runtimeVars = new Map<string, Record<string, string>>()

/** In-flight requests, so the UI can cancel one. */
const inFlight = new Map<string, AbortController>()

function ok<T>(value: T): Result<T> {
  return { ok: true, value }
}

function fail(err: unknown): Result<never> {
  return { ok: false, error: err instanceof Error ? err.message : String(err) }
}

async function loadWorkspace(rootDir: string): Promise<LoadedWorkspace> {
  const [collection, environments] = await Promise.all([
    loadCollection(rootDir),
    loadEnvironments(rootDir)
  ])
  return { collection, environments: mergeLocalEnvironments(environments) }
}

async function adoptWorkspace(rootDir: string): Promise<LoadedWorkspace> {
  const loaded = await loadWorkspace(rootDir)
  await rememberWorkspace({ rootDir, name: loaded.collection.name, openedAt: Date.now() })
  watchWorkspace(rootDir)
  return loaded
}

function scopesFor(
  collection: Collection,
  environments: Environment[],
  environmentName: string | undefined
): VariableScopes {
  const toRecord = (rows: { name: string; value: string; enabled: boolean }[]): Record<string, string> =>
    Object.fromEntries(rows.filter((r) => r.enabled && r.name).map((r) => [r.name, r.value]))

  const env = environments.find((e) => e.name === environmentName)
  const runtime = runtimeVars.get(collection.rootDir) ?? {}
  runtimeVars.set(collection.rootDir, runtime)

  return {
    collection: toRecord(collection.variables),
    environment: env ? toRecord(env.values) : {},
    runtime
  }
}

/** Depth-first list of requests under `target`, in tree order. */
function collectRequests(nodes: TreeNode[], target: string): RequestNode[] {
  const out: RequestNode[] = []

  const walk = (list: TreeNode[], inside: boolean): void => {
    for (const node of list) {
      if (node.kind === 'folder') {
        walk(node.children, inside || node.dirPath === target)
      } else if (inside || path.dirname(node.filePath) === target) {
        out.push(node)
      }
    }
  }

  walk(nodes, false)
  return out
}

function focusedWindow(): BrowserWindow | null {
  return BrowserWindow.getFocusedWindow() ?? BrowserWindow.getAllWindows()[0] ?? null
}

type Handler = (arg: never) => Promise<Result<unknown>>

const handlers: Record<InvokeName, Handler> = {
  'state.get': async () => ok(await loadState()),

  'state.setActiveDir': async (dir: string) => {
    try {
      return ok<WorkspaceState>(await setActiveDir(dir))
    } catch (err) {
      return fail(err)
    }
  },

  'state.setActiveEnv': async ({ dir, name }: { dir: string; name: string }) => {
    try {
      return ok(await setActiveEnv(dir, name))
    } catch (err) {
      return fail(err)
    }
  },

  'state.setSettings': async (settings: RequestSettings) => {
    try {
      return ok(await setSettings(settings))
    } catch (err) {
      return fail(err)
    }
  },

  'state.forget': async (dir: string) => {
    try {
      return ok(await forgetWorkspace(dir))
    } catch (err) {
      return fail(err)
    }
  },

  'workspace.open': async () => {
    const window = focusedWindow()
    if (!window) return fail(new Error('No window to attach a dialog to'))

    const picked = await dialog.showOpenDialog(window, {
      title: 'Open collection',
      properties: ['openDirectory'],
      buttonLabel: 'Open'
    })
    if (picked.canceled || !picked.filePaths[0]) return ok(null)

    try {
      return ok(await adoptWorkspace(picked.filePaths[0]))
    } catch (err) {
      return fail(err)
    }
  },

  'workspace.create': async () => {
    const window = focusedWindow()
    if (!window) return fail(new Error('No window to attach a dialog to'))

    const picked = await dialog.showSaveDialog(window, {
      title: 'New collection',
      buttonLabel: 'Create',
      defaultPath: 'my-api'
    })
    if (picked.canceled || !picked.filePath) return ok(null)

    try {
      await initCollection(picked.filePath, path.basename(picked.filePath))
      return ok(await adoptWorkspace(picked.filePath))
    } catch (err) {
      return fail(err)
    }
  },

  'workspace.load': async (rootDir: string) => {
    try {
      return ok(await adoptWorkspace(rootDir))
    } catch (err) {
      return fail(err)
    }
  },

  'request.save': async (request: RequestNode) => {
    try {
      await saveRequest(request)
      return ok(request)
    } catch (err) {
      return fail(err)
    }
  },

  'request.create': async ({ dir, name }: { dir: string; name: string }) => {
    try {
      return ok(await createRequest(dir, name))
    } catch (err) {
      return fail(err)
    }
  },

  'request.rename': async ({ request, name }: { request: RequestNode; name: string }) => {
    try {
      return ok(await renameRequest(request, name))
    } catch (err) {
      return fail(err)
    }
  },

  'request.remove': async (target: string) => {
    try {
      await deleteNode(target)
      return ok(null)
    } catch (err) {
      return fail(err)
    }
  },

  'request.send': async ({ request, collection, environmentName, settings }: SendArgs) => {
    const controller = new AbortController()
    inFlight.set(request.id, controller)

    try {
      const environments = mergeLocalEnvironments(await loadEnvironments(collection.rootDir))
      const scopes = scopesFor(collection, environments, environmentName)

      const result = await runRequest(request, {
        collection,
        scopes,
        settings,
        signal: controller.signal
      })
      runtimeVars.set(collection.rootDir, scopes.runtime)
      return ok<ExecResult>(result)
    } catch (err) {
      return fail(err)
    } finally {
      inFlight.delete(request.id)
    }
  },

  'request.cancel': async (requestId: string) => {
    inFlight.get(requestId)?.abort()
    return ok(null)
  },

  'folder.create': async ({ parentDir, name }: { parentDir: string; name: string }) => {
    try {
      return ok(await createFolder(parentDir, name))
    } catch (err) {
      return fail(err)
    }
  },

  'folder.run': async ({ target, collection, environmentName, settings }: RunFolderArgs) => {
    const controller = new AbortController()
    const runId = `run:${target}`
    inFlight.set(runId, controller)

    try {
      const environments = mergeLocalEnvironments(await loadEnvironments(collection.rootDir))
      const scopes = scopesFor(collection, environments, environmentName)
      const requests =
        target === collection.rootDir
          ? collectAll(collection.children)
          : collectRequests(collection.children, target)

      const window = focusedWindow()
      const summary = await runSequence(
        requests,
        { collection, scopes, settings, signal: controller.signal },
        (result) => window?.webContents.send(CHANNELS.runProgress, result)
      )
      runtimeVars.set(collection.rootDir, scopes.runtime)
      return ok<RunReport>(summary)
    } catch (err) {
      return fail(err)
    } finally {
      inFlight.delete(runId)
    }
  },

  'environment.save': async (env: Environment) => {
    try {
      await saveEnvironment(env)
      const rootDir = path.dirname(path.dirname(env.filePath))
      return ok(mergeLocalEnvironments(await loadEnvironments(rootDir)))
    } catch (err) {
      return fail(err)
    }
  },

  'environment.remove': async (filePath: string) => {
    try {
      const rootDir = path.dirname(path.dirname(filePath))
      await fs.rm(filePath, { force: true })
      return ok(mergeLocalEnvironments(await loadEnvironments(rootDir)))
    } catch (err) {
      return fail(err)
    }
  },

  'postman.importCollection': async () => {
    const window = focusedWindow()
    if (!window) return fail(new Error('No window to attach a dialog to'))

    const picked = await dialog.showOpenDialog(window, {
      title: 'Import Postman collection',
      filters: [{ name: 'Postman collection', extensions: ['json'] }],
      properties: ['openFile']
    })
    if (picked.canceled || !picked.filePaths[0]) return ok(null)

    try {
      const json = await fs.readFile(picked.filePaths[0], 'utf8')
      const imported = importCollection(json)

      const target = await dialog.showSaveDialog(window, {
        title: 'Save collection as',
        buttonLabel: 'Save',
        defaultPath: slugForDialog(imported.collection.name)
      })
      if (target.canceled || !target.filePath) return ok(null)

      const written = await writeCollection(target.filePath, imported.collection)
      await adoptWorkspace(target.filePath)

      return ok<ImportReport>({
        rootDir: target.filePath,
        name: imported.collection.name,
        requestsWritten: written.requestsWritten,
        warnings: imported.warnings
      })
    } catch (err) {
      return fail(err)
    }
  },

  'postman.importEnvironment': async (rootDir: string) => {
    const window = focusedWindow()
    if (!window) return fail(new Error('No window to attach a dialog to'))

    const picked = await dialog.showOpenDialog(window, {
      title: 'Import Postman environment',
      filters: [{ name: 'Postman environment', extensions: ['json'] }],
      properties: ['openFile']
    })
    if (picked.canceled || !picked.filePaths[0]) return ok(null)

    try {
      const json = await fs.readFile(picked.filePaths[0], 'utf8')
      if (!looksLikeEnvironment(json)) {
        return fail(new Error('That file looks like a collection, not an environment.'))
      }
      await writeEnvironment(rootDir, importEnvironment(json))
      return ok(mergeLocalEnvironments(await loadEnvironments(rootDir)))
    } catch (err) {
      return fail(err)
    }
  },

  'postman.exportCollection': async (collection: Collection) => {
    const window = focusedWindow()
    if (!window) return fail(new Error('No window to attach a dialog to'))

    const target = await dialog.showSaveDialog(window, {
      title: 'Export as Postman collection',
      defaultPath: `${slugForDialog(collection.name)}.postman_collection.json`,
      filters: [{ name: 'JSON', extensions: ['json'] }]
    })
    if (target.canceled || !target.filePath) return ok(null)

    try {
      // Re-read from disk so the export reflects saved files, not stale UI state.
      const fresh = await loadCollection(collection.rootDir)
      await fs.writeFile(target.filePath, exportCollection(fresh), 'utf8')
      shell.showItemInFolder(target.filePath)
      return ok(target.filePath)
    } catch (err) {
      return fail(err)
    }
  },

  'postman.exportEnvironment': async (env: Environment) => {
    const window = focusedWindow()
    if (!window) return fail(new Error('No window to attach a dialog to'))

    const target = await dialog.showSaveDialog(window, {
      title: 'Export as Postman environment',
      defaultPath: `${slugForDialog(env.name)}.postman_environment.json`,
      filters: [{ name: 'JSON', extensions: ['json'] }]
    })
    if (target.canceled || !target.filePath) return ok(null)

    try {
      await fs.writeFile(target.filePath, exportEnvironment(env), 'utf8')
      shell.showItemInFolder(target.filePath)
      return ok(target.filePath)
    } catch (err) {
      return fail(err)
    }
  },

  'collection.saveMeta': async (collection: Collection) => {
    try {
      await saveCollectionMeta(collection.rootDir, {
        name: collection.name,
        headers: collection.headers,
        auth: collection.auth,
        variables: collection.variables,
        scripts: collection.scripts
      })
      return ok(collection)
    } catch (err) {
      return fail(err)
    }
  }
}

function collectAll(nodes: TreeNode[]): RequestNode[] {
  return nodes.flatMap((node) => (node.kind === 'folder' ? collectAll(node.children) : [node]))
}

function slugForDialog(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'collection'
}

export function registerIpc(): void {
  ipcMain.handle(CHANNELS.invoke, async (_event, name: InvokeName, arg: unknown) => {
    const handler = handlers[name]
    if (!handler) return fail(new Error(`Unknown call: ${name}`))
    try {
      return await (handler as (a: unknown) => Promise<Result<unknown>>)(arg)
    } catch (err) {
      // A handler that throws anyway must still come back as a Result.
      return fail(err)
    }
  })
}
