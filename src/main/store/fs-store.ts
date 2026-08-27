/**
 * The collection store: a directory tree on disk, one YAML file per request.
 *
 *   my-api/
 *     collection.yaml            collection name, vars, shared headers/auth
 *     users/
 *       folder.yaml              optional; only for display name + ordering
 *       get-user.yaml
 *     environments/
 *       dev.yaml                 committed
 *       dev.local.yaml           gitignored, holds secrets
 *
 * Nothing here is cached. Every load re-reads the tree, so edits made in an
 * editor or pulled from git show up on the next refresh.
 */
import { promises as fs } from 'node:fs'
import path from 'node:path'
import { parse } from 'yaml'
import type { Collection, Environment, FolderNode, RequestNode, TreeNode } from '@shared/types.js'
import {
  collectionMetaFromYaml,
  collectionMetaToYaml,
  environmentFromYaml,
  environmentToYaml,
  requestFromYaml,
  requestToYaml,
  type CollectionMeta
} from './schema.js'

export const COLLECTION_FILE = 'collection.yaml'
export const FOLDER_FILE = 'folder.yaml'
export const ENV_DIR = 'environments'

const YAML_EXT = /\.ya?ml$/i
/** Never descend into these; they are not part of the request tree. */
const SKIP_DIRS = new Set(['node_modules', '.git', ENV_DIR])

/** Turns a display name into a filesystem-safe basename. */
export function slugify(name: string): string {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 60)
  return slug || 'untitled'
}

async function exists(target: string): Promise<boolean> {
  try {
    await fs.access(target)
    return true
  } catch {
    return false
  }
}

/** Appends `-2`, `-3`, ... until the path is free. */
async function uniquePath(dir: string, base: string, ext: string): Promise<string> {
  let candidate = path.join(dir, `${base}${ext}`)
  let n = 2
  while (await exists(candidate)) {
    candidate = path.join(dir, `${base}-${n}${ext}`)
    n++
  }
  return candidate
}

function sortNodes(nodes: TreeNode[]): TreeNode[] {
  return nodes.sort((a, b) => {
    // Folders first, then by explicit seq, then alphabetically.
    if (a.kind !== b.kind) return a.kind === 'folder' ? -1 : 1
    if (a.seq !== b.seq) return a.seq - b.seq
    return a.name.localeCompare(b.name)
  })
}

async function readTree(dir: string): Promise<TreeNode[]> {
  const entries = await fs.readdir(dir, { withFileTypes: true })
  const nodes: TreeNode[] = []

  for (const entry of entries) {
    const full = path.join(dir, entry.name)

    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(entry.name) || entry.name.startsWith('.')) continue
      nodes.push(await readFolder(full))
      continue
    }

    if (!entry.isFile()) continue
    if (!YAML_EXT.test(entry.name)) continue
    if (entry.name === COLLECTION_FILE || entry.name === FOLDER_FILE) continue

    const text = await fs.readFile(full, 'utf8')
    const fallbackName = entry.name.replace(YAML_EXT, '')
    try {
      nodes.push(requestFromYaml(text, full, fallbackName))
    } catch (err) {
      // A malformed file must not sink the whole tree; surface it as a stub.
      nodes.push({
        kind: 'request',
        id: full,
        filePath: full,
        name: `${fallbackName} (unreadable)`,
        method: 'GET',
        url: '',
        params: [],
        headers: [],
        body: { type: 'none' },
        auth: { type: 'inherit' },
        scripts: {},
        asserts: [],
        seq: 0,
        docs: `Failed to parse ${entry.name}: ${(err as Error).message}`
      })
    }
  }

  return sortNodes(nodes)
}

async function readFolder(dir: string): Promise<FolderNode> {
  let name = path.basename(dir)
  let seq = 0

  const metaPath = path.join(dir, FOLDER_FILE)
  if (await exists(metaPath)) {
    const raw = (parse(await fs.readFile(metaPath, 'utf8')) ?? {}) as Record<string, unknown>
    if (typeof raw.name === 'string' && raw.name) name = raw.name
    if (typeof raw.seq === 'number') seq = raw.seq
  }

  return { kind: 'folder', id: dir, name, dirPath: dir, children: await readTree(dir), seq }
}

export async function loadCollection(rootDir: string): Promise<Collection> {
  const metaPath = path.join(rootDir, COLLECTION_FILE)
  const fallbackName = path.basename(rootDir)

  const meta: CollectionMeta = (await exists(metaPath))
    ? collectionMetaFromYaml(await fs.readFile(metaPath, 'utf8'), fallbackName)
    : { name: fallbackName, headers: [], auth: { type: 'none' }, variables: [], scripts: {} }

  return { id: rootDir, rootDir, children: await readTree(rootDir), ...meta }
}

export async function loadEnvironments(rootDir: string): Promise<Environment[]> {
  const dir = path.join(rootDir, ENV_DIR)
  if (!(await exists(dir))) return []

  const entries = await fs.readdir(dir, { withFileTypes: true })
  const envs: Environment[] = []

  for (const entry of entries) {
    if (!entry.isFile() || !YAML_EXT.test(entry.name)) continue
    const full = path.join(dir, entry.name)
    const base = entry.name.replace(YAML_EXT, '')
    const local = base.endsWith('.local')
    const text = await fs.readFile(full, 'utf8')
    envs.push(environmentFromYaml(text, full, base.replace(/\.local$/, ''), local))
  }

  return envs.sort((a, b) => a.name.localeCompare(b.name))
}

/**
 * Merges `name.yaml` with `name.local.yaml`, the local file winning and its
 * values marked secret. Lets a team commit variable names without values.
 */
export function mergeLocalEnvironments(envs: Environment[]): Environment[] {
  const byName = new Map<string, Environment>()

  for (const env of envs.filter((e) => !e.local)) {
    byName.set(env.name, { ...env, values: [...env.values] })
  }

  for (const local of envs.filter((e) => e.local)) {
    const base = byName.get(local.name)
    if (!base) {
      byName.set(local.name, {
        ...local,
        values: local.values.map((v) => ({ ...v, secret: true }))
      })
      continue
    }
    for (const value of local.values) {
      const idx = base.values.findIndex((v) => v.name === value.name)
      const merged = { ...value, secret: true }
      if (idx >= 0) base.values[idx] = merged
      else base.values.push(merged)
    }
  }

  return [...byName.values()].sort((a, b) => a.name.localeCompare(b.name))
}

export async function saveRequest(request: RequestNode): Promise<void> {
  await fs.mkdir(path.dirname(request.filePath), { recursive: true })
  await fs.writeFile(request.filePath, requestToYaml(request), 'utf8')
}

export async function saveCollectionMeta(rootDir: string, meta: CollectionMeta): Promise<void> {
  await fs.mkdir(rootDir, { recursive: true })
  await fs.writeFile(path.join(rootDir, COLLECTION_FILE), collectionMetaToYaml(meta), 'utf8')
}

export async function saveEnvironment(env: Environment): Promise<void> {
  await fs.mkdir(path.dirname(env.filePath), { recursive: true })
  await fs.writeFile(env.filePath, environmentToYaml(env), 'utf8')
}

export async function createRequest(dir: string, name: string): Promise<RequestNode> {
  const filePath = await uniquePath(dir, slugify(name), '.yaml')
  const request: RequestNode = {
    kind: 'request',
    id: filePath,
    filePath,
    name,
    method: 'GET',
    url: '',
    params: [],
    headers: [],
    body: { type: 'none' },
    auth: { type: 'inherit' },
    scripts: {},
    asserts: [],
    seq: 0
  }
  await saveRequest(request)
  return request
}

export async function createFolder(parentDir: string, name: string): Promise<string> {
  let dir = path.join(parentDir, slugify(name))
  let n = 2
  while (await exists(dir)) {
    dir = path.join(parentDir, `${slugify(name)}-${n}`)
    n++
  }
  await fs.mkdir(dir, { recursive: true })
  // Only needed when the display name differs from the directory name.
  if (path.basename(dir) !== name) {
    await fs.writeFile(
      path.join(dir, FOLDER_FILE),
      collectionMetaToYaml({
        name,
        headers: [],
        auth: { type: 'none' },
        variables: [],
        scripts: {}
      }),
      'utf8'
    )
  }
  return dir
}

/** Removes a request file or a folder and everything under it. */
export async function deleteNode(target: string): Promise<void> {
  const stat = await fs.stat(target)
  if (stat.isDirectory()) await fs.rm(target, { recursive: true, force: true })
  else await fs.rm(target, { force: true })
}

/** Moves a request to a new file when its name changes, keeping the slug in sync. */
export async function renameRequest(
  request: RequestNode,
  newName: string
): Promise<RequestNode> {
  const dir = path.dirname(request.filePath)
  const currentBase = path.basename(request.filePath).replace(YAML_EXT, '')
  const desiredBase = slugify(newName)

  let filePath = request.filePath
  if (currentBase !== desiredBase) {
    filePath = await uniquePath(dir, desiredBase, '.yaml')
    await fs.rm(request.filePath, { force: true })
  }

  const renamed: RequestNode = { ...request, name: newName, filePath, id: filePath }
  await saveRequest(renamed)
  return renamed
}

/** Creates the skeleton of a brand-new collection directory. */
export async function initCollection(rootDir: string, name: string): Promise<void> {
  await fs.mkdir(path.join(rootDir, ENV_DIR), { recursive: true })
  await saveCollectionMeta(rootDir, {
    name,
    headers: [],
    auth: { type: 'none' },
    variables: [],
    scripts: {}
  })
  const gitignore = path.join(rootDir, '.gitignore')
  if (!(await exists(gitignore))) {
    await fs.writeFile(gitignore, `${ENV_DIR}/*.local.yaml\n`, 'utf8')
  }
}
