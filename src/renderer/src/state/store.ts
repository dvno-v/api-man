/**
 * All renderer state in one store.
 *
 * The collection tree on disk is the source of truth; this holds the loaded
 * copy plus the things that only exist while the app is open — which tabs are
 * up, which requests have unsaved edits, and the last response for each.
 */
import { create } from 'zustand'
import type {
  Collection,
  Environment,
  ExecResult,
  RequestNode,
  RequestSettings,
  TreeNode
} from '@shared/types.js'
import { DEFAULT_SETTINGS } from '@shared/types.js'
import type { Result, WorkspaceRef } from '@shared/ipc.js'

export interface Toast {
  id: number
  kind: 'info' | 'error' | 'success'
  text: string
  /** Longer detail shown under the message, e.g. import warnings. */
  detail?: string
}

export interface DialogRequest {
  kind: 'text' | 'confirm'
  title: string
  /** Shown under the title; the question being asked. */
  message?: string
  defaultValue?: string
  placeholder?: string
  confirmLabel: string
  /** Styles the confirm button as destructive. */
  danger?: boolean
  /** Resolves with the entered text, or null when cancelled. */
  resolve: (value: string | null) => void
}

interface State {
  ready: boolean
  workspaces: WorkspaceRef[]
  settings: RequestSettings

  collection?: Collection
  environments: Environment[]
  activeEnv: string

  /** File paths of open requests, in tab order. */
  openIds: string[]
  activeId?: string
  /** Working copies, including unsaved edits. */
  drafts: Record<string, RequestNode>
  /** Saved copies, for dirty comparison. */
  saved: Record<string, RequestNode>

  responses: Record<string, ExecResult>
  sending: Record<string, boolean>
  runningFolder?: string

  toasts: Toast[]
  /** The dialog currently on screen, if any. */
  dialog?: DialogRequest
}

interface Actions {
  boot(): Promise<void>
  openWorkspace(): Promise<void>
  createWorkspace(): Promise<void>
  loadWorkspace(rootDir: string): Promise<void>
  refresh(): Promise<void>
  forgetWorkspace(rootDir: string): Promise<void>

  openRequest(request: RequestNode): void
  closeRequest(id: string): void
  setActive(id: string): void
  edit(id: string, patch: Partial<RequestNode>): void
  save(id: string): Promise<void>
  saveActive(): Promise<void>
  revert(id: string): void

  createRequest(dir: string, name: string): Promise<void>
  createFolder(parentDir: string, name: string): Promise<void>
  renameRequest(id: string, name: string): Promise<void>
  remove(target: string): Promise<void>

  send(id: string): Promise<void>
  cancel(id: string): Promise<void>
  runFolder(target: string): Promise<void>

  setEnv(name: string): Promise<void>
  saveEnvironment(env: Environment): Promise<void>
  removeEnvironment(filePath: string): Promise<void>
  saveCollectionMeta(patch: Partial<Collection>): Promise<void>
  setSettings(settings: RequestSettings): Promise<void>

  importPostman(): Promise<void>
  importPostmanEnvironment(): Promise<void>
  exportPostman(): Promise<void>
  exportPostmanEnvironment(env: Environment): Promise<void>

  notify(kind: Toast['kind'], text: string, detail?: string): void
  dismiss(id: number): void

  /** Asks for a line of text. Resolves to null if the user cancels. */
  askText(options: Omit<DialogRequest, 'kind' | 'resolve' | 'confirmLabel'> & {
    confirmLabel?: string
  }): Promise<string | null>
  /** Asks a yes/no question. */
  askConfirm(options: Omit<DialogRequest, 'kind' | 'resolve' | 'confirmLabel'> & {
    confirmLabel?: string
  }): Promise<boolean>
  closeDialog(value: string | null): void
}

export type Store = State & Actions

const api = (): Window['apiman'] => window.apiman

/** Unwraps a Result, showing a toast and returning undefined on failure. */
function unwrap<T>(result: Result<T>, notify: Store['notify']): T | undefined {
  if (result.ok) return result.value
  notify('error', result.error)
  return undefined
}

export function findNode(nodes: TreeNode[], id: string): TreeNode | undefined {
  for (const node of nodes) {
    if (node.id === id) return node
    if (node.kind === 'folder') {
      const found = findNode(node.children, id)
      if (found) return found
    }
  }
  return undefined
}

export function allRequests(nodes: TreeNode[]): RequestNode[] {
  return nodes.flatMap((node) => (node.kind === 'folder' ? allRequests(node.children) : [node]))
}

let toastId = 0

export const useStore = create<Store>((set, get) => ({
  ready: false,
  workspaces: [],
  settings: DEFAULT_SETTINGS,
  environments: [],
  activeEnv: '',
  openIds: [],
  drafts: {},
  saved: {},
  responses: {},
  sending: {},
  toasts: [],

  notify: (kind, text, detail) => {
    const id = ++toastId
    set((s) => ({ toasts: [...s.toasts, { id, kind, text, ...(detail ? { detail } : {}) }] }))
    // Errors stay until dismissed; everything else clears itself.
    if (kind !== 'error') setTimeout(() => get().dismiss(id), 3500)
  },

  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  // Electron does not implement window.prompt (it throws) and window.confirm
  // blocks on a native dialog, so both are handled in-app.
  askText: (options) =>
    new Promise((resolve) => {
      set({
        dialog: { kind: 'text', confirmLabel: 'Create', ...options, resolve }
      })
    }),

  askConfirm: (options) =>
    new Promise((resolve) => {
      set({
        dialog: {
          kind: 'confirm',
          confirmLabel: 'Confirm',
          ...options,
          resolve: (value) => resolve(value !== null)
        }
      })
    }),

  closeDialog: (value) => {
    const { dialog } = get()
    set({ dialog: undefined })
    dialog?.resolve(value)
  },

  boot: async () => {
    const state = unwrap(await api().state.get(), get().notify)
    // Without persisted state the app still opens; it just has no recents.
    set({
      workspaces: state?.workspaces ?? [],
      settings: state?.settings ?? DEFAULT_SETTINGS,
      ready: true
    })
    if (state?.activeDir) await get().loadWorkspace(state.activeDir)
  },

  loadWorkspace: async (rootDir) => {
    const loaded = unwrap(await api().workspace.load(rootDir), get().notify)
    if (!loaded) return

    const appState = unwrap(await api().state.get(), get().notify)
    set({
      collection: loaded.collection,
      environments: loaded.environments,
      activeEnv: appState?.activeEnv[rootDir] ?? loaded.environments[0]?.name ?? '',
      workspaces: appState?.workspaces ?? get().workspaces,
      openIds: [],
      drafts: {},
      saved: {},
      responses: {}
    })
  },

  openWorkspace: async () => {
    const loaded = unwrap(await api().workspace.open(), get().notify)
    if (loaded) await get().loadWorkspace(loaded.collection.rootDir)
  },

  createWorkspace: async () => {
    const loaded = unwrap(await api().workspace.create(), get().notify)
    if (loaded) {
      await get().loadWorkspace(loaded.collection.rootDir)
      get().notify('success', `Created ${loaded.collection.name}`)
    }
  },

  forgetWorkspace: async (rootDir) => {
    const state = unwrap(await api().state.forget(rootDir), get().notify)
    if (state) set({ workspaces: state.workspaces })
  },

  /**
   * Re-reads the tree from disk while keeping open tabs and unsaved edits.
   * A file deleted underneath us closes its tab rather than leaving a ghost.
   */
  refresh: async () => {
    const { collection, drafts, saved, openIds } = get()
    if (!collection) return

    const loaded = unwrap(await api().workspace.load(collection.rootDir), get().notify)
    if (!loaded) return

    const onDisk = new Map(allRequests(loaded.collection.children).map((r) => [r.id, r]))
    const nextDrafts: Record<string, RequestNode> = {}
    const nextSaved: Record<string, RequestNode> = {}

    for (const id of openIds) {
      const fresh = onDisk.get(id)
      if (!fresh) continue
      const draft = drafts[id]
      const wasDirty = draft && JSON.stringify(draft) !== JSON.stringify(saved[id])
      // Unsaved edits win over what the file now says; the user can revert.
      nextDrafts[id] = wasDirty ? draft : fresh
      nextSaved[id] = fresh
    }

    const nextOpen = openIds.filter((id) => onDisk.has(id))
    set({
      collection: loaded.collection,
      environments: loaded.environments,
      openIds: nextOpen,
      drafts: nextDrafts,
      saved: nextSaved,
      ...(get().activeId && nextOpen.includes(get().activeId as string)
        ? {}
        : { activeId: nextOpen[nextOpen.length - 1] })
    })
  },

  openRequest: (request) => {
    set((s) => ({
      openIds: s.openIds.includes(request.id) ? s.openIds : [...s.openIds, request.id],
      activeId: request.id,
      drafts: { ...s.drafts, [request.id]: s.drafts[request.id] ?? request },
      saved: { ...s.saved, [request.id]: request }
    }))
  },

  closeRequest: (id) => {
    set((s) => {
      const openIds = s.openIds.filter((open) => open !== id)
      const drafts = { ...s.drafts }
      const saved = { ...s.saved }
      delete drafts[id]
      delete saved[id]
      return {
        openIds,
        drafts,
        saved,
        ...(s.activeId === id ? { activeId: openIds[openIds.length - 1] } : {})
      }
    })
  },

  setActive: (id) => set({ activeId: id }),

  edit: (id, patch) =>
    set((s) => {
      const current = s.drafts[id]
      if (!current) return {}
      return { drafts: { ...s.drafts, [id]: { ...current, ...patch } } }
    }),

  save: async (id) => {
    const draft = get().drafts[id]
    if (!draft) return

    const savedRequest = unwrap(await api().request.save(draft), get().notify)
    if (!savedRequest) return

    set((s) => ({ saved: { ...s.saved, [id]: savedRequest } }))
    await get().refresh()
  },

  saveActive: async () => {
    const { activeId } = get()
    if (activeId) await get().save(activeId)
  },

  revert: (id) =>
    set((s) => {
      const original = s.saved[id]
      return original ? { drafts: { ...s.drafts, [id]: original } } : {}
    }),

  createRequest: async (dir, name) => {
    const created = unwrap(await api().request.create(dir, name), get().notify)
    if (!created) return
    await get().refresh()
    get().openRequest(created)
  },

  createFolder: async (parentDir, name) => {
    if (!unwrap(await api().folder.create(parentDir, name), get().notify)) return
    await get().refresh()
  },

  renameRequest: async (id, name) => {
    const draft = get().drafts[id] ?? findNode(get().collection?.children ?? [], id)
    if (!draft || draft.kind !== 'request') return

    const renamed = unwrap(await api().request.rename(draft, name), get().notify)
    if (!renamed) return

    // The file moved, so the id moved with it: swap the tab over.
    set((s) => {
      const drafts = { ...s.drafts }
      const saved = { ...s.saved }
      delete drafts[id]
      delete saved[id]
      return {
        openIds: s.openIds.map((open) => (open === id ? renamed.id : open)),
        activeId: s.activeId === id ? renamed.id : s.activeId,
        drafts: { ...drafts, [renamed.id]: renamed },
        saved: { ...saved, [renamed.id]: renamed }
      }
    })
    await get().refresh()
  },

  remove: async (target) => {
    if (!unwrap(await api().request.remove(target), get().notify)) return
    get().closeRequest(target)
    await get().refresh()
  },

  send: async (id) => {
    const { drafts, collection, activeEnv, settings } = get()
    const request = drafts[id]
    if (!request || !collection) return

    set((s) => ({ sending: { ...s.sending, [id]: true } }))
    try {
      const result = unwrap(
        await api().request.send({ request, collection, environmentName: activeEnv, settings }),
        get().notify
      )
      if (result) set((s) => ({ responses: { ...s.responses, [id]: result } }))
    } finally {
      set((s) => ({ sending: { ...s.sending, [id]: false } }))
    }
  },

  cancel: async (id) => {
    await api().request.cancel(id)
  },

  runFolder: async (target) => {
    const { collection, activeEnv, settings } = get()
    if (!collection) return

    set({ runningFolder: target })
    try {
      const report = unwrap(
        await api().folder.run({ target, collection, environmentName: activeEnv, settings }),
        get().notify
      )
      if (report) {
        const failed = report.failed + report.errored
        get().notify(
          failed > 0 ? 'error' : 'success',
          `${report.results.length} request${report.results.length === 1 ? '' : 's'} · ` +
            `${report.passed} passed · ${failed} failed · ${Math.round(report.durationMs)} ms`
        )
      }
    } finally {
      set({ runningFolder: undefined })
    }
  },

  setEnv: async (name) => {
    const { collection } = get()
    if (!collection) return
    set({ activeEnv: name })
    await api().state.setActiveEnv(collection.rootDir, name)
  },

  saveEnvironment: async (env) => {
    const environments = unwrap(await api().environment.save(env), get().notify)
    if (environments) set({ environments })
  },

  removeEnvironment: async (filePath) => {
    const environments = unwrap(await api().environment.remove(filePath), get().notify)
    if (environments) {
      set((s) => ({
        environments,
        activeEnv: environments.some((e) => e.name === s.activeEnv)
          ? s.activeEnv
          : (environments[0]?.name ?? '')
      }))
    }
  },

  saveCollectionMeta: async (patch) => {
    const { collection } = get()
    if (!collection) return

    const next = { ...collection, ...patch }
    const updated = unwrap(await api().collection.saveMeta(next), get().notify)
    if (updated) set({ collection: next })
  },

  setSettings: async (settings) => {
    const state = unwrap(await api().state.setSettings(settings), get().notify)
    if (state) set({ settings: state.settings })
  },

  importPostman: async () => {
    const report = unwrap(await api().postman.importCollection(), get().notify)
    if (!report) return

    await get().loadWorkspace(report.rootDir)
    get().notify(
      report.warnings.length > 0 ? 'info' : 'success',
      `Imported ${report.requestsWritten} request${report.requestsWritten === 1 ? '' : 's'} into ${report.name}`,
      report.warnings.join('\n')
    )
  },

  importPostmanEnvironment: async () => {
    const { collection } = get()
    if (!collection) return

    const environments = unwrap(
      await api().postman.importEnvironment(collection.rootDir),
      get().notify
    )
    if (environments) {
      set({ environments })
      get().notify('success', 'Environment imported')
    }
  },

  exportPostman: async () => {
    const { collection } = get()
    if (!collection) return

    const written = unwrap(await api().postman.exportCollection(collection), get().notify)
    if (written) get().notify('success', `Exported to ${written}`)
  },

  exportPostmanEnvironment: async (env) => {
    const written = unwrap(await api().postman.exportEnvironment(env), get().notify)
    if (written) get().notify('success', `Exported to ${written}`)
  }
}))

/** True when the draft differs from what is on disk. */
export function isDirty(store: Store, id: string): boolean {
  const draft = store.drafts[id]
  const saved = store.saved[id]
  if (!draft || !saved) return false
  return JSON.stringify(draft) !== JSON.stringify(saved)
}
