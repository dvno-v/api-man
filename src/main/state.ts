/** Persisted app state: which workspaces exist, which environment is active. */
import { promises as fs } from 'node:fs'
import path from 'node:path'
import { app } from 'electron'
import type { WorkspaceRef, WorkspaceState } from '@shared/ipc.js'
import { DEFAULT_SETTINGS } from '@shared/types.js'

const MAX_WORKSPACES = 20

function emptyState(): WorkspaceState {
  return { workspaces: [], activeEnv: {}, settings: { ...DEFAULT_SETTINGS } }
}

function statePath(): string {
  return path.join(app.getPath('userData'), 'workspaces.json')
}

let cached: WorkspaceState | undefined

export async function loadState(): Promise<WorkspaceState> {
  if (cached) return cached

  try {
    const parsed = JSON.parse(await fs.readFile(statePath(), 'utf8')) as Partial<WorkspaceState>
    cached = {
      workspaces: Array.isArray(parsed.workspaces) ? parsed.workspaces : [],
      ...(parsed.activeDir ? { activeDir: parsed.activeDir } : {}),
      activeEnv: parsed.activeEnv ?? {},
      settings: { ...DEFAULT_SETTINGS, ...parsed.settings }
    }
  } catch {
    // No file yet, or it was corrupted: start clean rather than refusing to boot.
    cached = emptyState()
  }
  return cached
}

async function persist(state: WorkspaceState): Promise<WorkspaceState> {
  cached = state
  await fs.mkdir(path.dirname(statePath()), { recursive: true })
  await fs.writeFile(statePath(), `${JSON.stringify(state, null, 2)}\n`, 'utf8')
  return state
}

export async function rememberWorkspace(ref: WorkspaceRef): Promise<WorkspaceState> {
  const state = await loadState()
  const others = state.workspaces.filter((w) => w.rootDir !== ref.rootDir)
  return persist({
    ...state,
    workspaces: [ref, ...others].slice(0, MAX_WORKSPACES),
    activeDir: ref.rootDir
  })
}

export async function forgetWorkspace(rootDir: string): Promise<WorkspaceState> {
  const state = await loadState()
  const workspaces = state.workspaces.filter((w) => w.rootDir !== rootDir)
  const next: WorkspaceState = { ...state, workspaces }
  if (state.activeDir === rootDir) delete next.activeDir
  return persist(next)
}

export async function setActiveDir(rootDir: string): Promise<WorkspaceState> {
  return persist({ ...(await loadState()), activeDir: rootDir })
}

export async function setActiveEnv(rootDir: string, name: string): Promise<WorkspaceState> {
  const state = await loadState()
  return persist({ ...state, activeEnv: { ...state.activeEnv, [rootDir]: name } })
}

export async function setSettings(
  settings: WorkspaceState['settings']
): Promise<WorkspaceState> {
  return persist({ ...(await loadState()), settings })
}
