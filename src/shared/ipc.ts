/** The contract between the renderer and the main process. */
import type {
  Collection,
  Environment,
  ExecResult,
  RequestNode,
  RequestSettings,
  TreeNode
} from './types.js'

export interface WorkspaceRef {
  rootDir: string
  name: string
  /** Epoch ms of the last time this workspace was opened. */
  openedAt: number
}

export interface WorkspaceState {
  workspaces: WorkspaceRef[]
  activeDir?: string
  /** Selected environment name, per workspace directory. */
  activeEnv: Record<string, string>
  settings: RequestSettings
}

export interface LoadedWorkspace {
  collection: Collection
  environments: Environment[]
}

export interface ImportReport {
  rootDir: string
  name: string
  requestsWritten: number
  warnings: string[]
}

export interface SendArgs {
  request: RequestNode
  collection: Collection
  environmentName?: string
  settings: RequestSettings
}

export interface RunFolderArgs {
  /** Absolute path of the folder to run, or the collection root for everything. */
  target: string
  collection: Collection
  environmentName?: string
  settings: RequestSettings
}

export interface RunReport {
  results: ExecResult[]
  passed: number
  failed: number
  errored: number
  durationMs: number
}

/** Every call returns this shape; the renderer never sees a thrown exception. */
export type Result<T> = { ok: true; value: T } | { ok: false; error: string }

export interface ApiManBridge {
  state: {
    get(): Promise<Result<WorkspaceState>>
    setActiveDir(dir: string): Promise<Result<WorkspaceState>>
    setActiveEnv(dir: string, name: string): Promise<Result<WorkspaceState>>
    setSettings(settings: RequestSettings): Promise<Result<WorkspaceState>>
    forget(dir: string): Promise<Result<WorkspaceState>>
  }
  workspace: {
    open(): Promise<Result<LoadedWorkspace | null>>
    create(): Promise<Result<LoadedWorkspace | null>>
    load(rootDir: string): Promise<Result<LoadedWorkspace>>
  }
  request: {
    save(request: RequestNode): Promise<Result<RequestNode>>
    create(dir: string, name: string): Promise<Result<RequestNode>>
    rename(request: RequestNode, name: string): Promise<Result<RequestNode>>
    remove(target: string): Promise<Result<null>>
    send(args: SendArgs): Promise<Result<ExecResult>>
    cancel(requestId: string): Promise<Result<null>>
  }
  folder: {
    create(parentDir: string, name: string): Promise<Result<string>>
    run(args: RunFolderArgs): Promise<Result<RunReport>>
  }
  environment: {
    save(env: Environment): Promise<Result<Environment[]>>
    remove(filePath: string): Promise<Result<Environment[]>>
  }
  postman: {
    importCollection(): Promise<Result<ImportReport | null>>
    importEnvironment(rootDir: string): Promise<Result<Environment[] | null>>
    exportCollection(collection: Collection): Promise<Result<string | null>>
    exportEnvironment(env: Environment): Promise<Result<string | null>>
  }
  collection: {
    saveMeta(collection: Collection): Promise<Result<Collection>>
  }
  /** Streams per-request results while a folder run is in flight. */
  onRunProgress(handler: (result: ExecResult) => void): () => void
  /** Fires when the collection directory changes on disk (git pull, editor save). */
  onTreeChanged(handler: (rootDir: string) => void): () => void
}

/** Node/OS facts the renderer shows but cannot read itself. */
export interface HostInfo {
  platform: string
  versions: { electron: string; node: string; chrome: string }
  appVersion: string
}

export interface Bridge extends ApiManBridge {
  host: HostInfo
}

declare global {
  interface Window {
    apiman: Bridge
  }
}

export const CHANNELS = {
  invoke: 'apiman:invoke',
  runProgress: 'apiman:run-progress',
  treeChanged: 'apiman:tree-changed'
} as const

/** Names every `invoke` call routes on; kept in one place so both sides agree. */
export type InvokeName =
  | 'state.get'
  | 'state.setActiveDir'
  | 'state.setActiveEnv'
  | 'state.setSettings'
  | 'state.forget'
  | 'workspace.open'
  | 'workspace.create'
  | 'workspace.load'
  | 'request.save'
  | 'request.create'
  | 'request.rename'
  | 'request.remove'
  | 'request.send'
  | 'request.cancel'
  | 'folder.create'
  | 'folder.run'
  | 'environment.save'
  | 'environment.remove'
  | 'postman.importCollection'
  | 'postman.importEnvironment'
  | 'postman.exportCollection'
  | 'postman.exportEnvironment'
  | 'collection.saveMeta'

export type { Collection, Environment, ExecResult, RequestNode, RequestSettings, TreeNode }
