/**
 * The only surface the renderer can reach.
 *
 * Everything is funnelled through one `invoke` channel with a fixed set of
 * names — the renderer cannot name an arbitrary channel, pass a raw path to a
 * privileged API, or reach Node.
 */
import { contextBridge, ipcRenderer } from 'electron'
import { CHANNELS, type Bridge, type InvokeName } from '@shared/ipc.js'
import type {
  Collection,
  Environment,
  ExecResult,
  RequestNode,
  RequestSettings
} from '@shared/types.js'
import type { RunFolderArgs, SendArgs } from '@shared/ipc.js'

function call<T>(name: InvokeName, arg?: unknown): Promise<T> {
  return ipcRenderer.invoke(CHANNELS.invoke, name, arg) as Promise<T>
}

function subscribe<T>(channel: string, handler: (payload: T) => void): () => void {
  const listener = (_event: unknown, payload: T): void => handler(payload)
  ipcRenderer.on(channel, listener)
  return () => ipcRenderer.removeListener(channel, listener)
}

const bridge: Bridge = {
  state: {
    get: () => call('state.get'),
    setActiveDir: (dir) => call('state.setActiveDir', dir),
    setActiveEnv: (dir, name) => call('state.setActiveEnv', { dir, name }),
    setSettings: (settings: RequestSettings) => call('state.setSettings', settings),
    forget: (dir) => call('state.forget', dir)
  },
  workspace: {
    open: () => call('workspace.open'),
    create: () => call('workspace.create'),
    load: (rootDir) => call('workspace.load', rootDir)
  },
  request: {
    save: (request: RequestNode) => call('request.save', request),
    create: (dir, name) => call('request.create', { dir, name }),
    rename: (request: RequestNode, name) => call('request.rename', { request, name }),
    remove: (target) => call('request.remove', target),
    send: (args: SendArgs) => call('request.send', args),
    cancel: (requestId) => call('request.cancel', requestId)
  },
  folder: {
    create: (parentDir, name) => call('folder.create', { parentDir, name }),
    run: (args: RunFolderArgs) => call('folder.run', args)
  },
  environment: {
    save: (env: Environment) => call('environment.save', env),
    remove: (filePath) => call('environment.remove', filePath)
  },
  postman: {
    importCollection: () => call('postman.importCollection'),
    importEnvironment: (rootDir) => call('postman.importEnvironment', rootDir),
    exportCollection: (collection: Collection) => call('postman.exportCollection', collection),
    exportEnvironment: (env: Environment) => call('postman.exportEnvironment', env)
  },
  collection: {
    saveMeta: (collection: Collection) => call('collection.saveMeta', collection)
  },
  onRunProgress: (handler) => subscribe<ExecResult>(CHANNELS.runProgress, handler),
  onTreeChanged: (handler) => subscribe<string>(CHANNELS.treeChanged, handler),
  host: {
    platform: process.platform,
    versions: {
      electron: process.versions.electron ?? '',
      node: process.versions.node ?? '',
      chrome: process.versions.chrome ?? ''
    },
    appVersion: process.env.npm_package_version ?? ''
  }
}

contextBridge.exposeInMainWorld('apiman', bridge)

/** Menu items are relayed as plain DOM events so the UI can listen for them. */
for (const channel of [
  'menu:new-request',
  'menu:open-collection',
  'menu:import-postman',
  'menu:export-postman',
  'menu:save',
  'menu:send',
  'menu:run-folder'
]) {
  ipcRenderer.on(channel, () => window.dispatchEvent(new CustomEvent(channel)))
}
