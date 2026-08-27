/**
 * Materialises an in-memory collection (typically fresh from a Postman import)
 * as a directory of YAML files.
 *
 * Names are slugged for the filesystem and de-duplicated per directory, while
 * the original display name is preserved inside the file. Ordering is kept via
 * `seq` so the tree renders exactly as it did in Postman.
 */
import { promises as fs } from 'node:fs'
import path from 'node:path'
import type { Collection, Environment, TreeNode } from '@shared/types.js'
import { environmentToYaml, requestToYaml } from './schema.js'
import { ENV_DIR, FOLDER_FILE, saveCollectionMeta, slugify } from './fs-store.js'
import { collectionMetaToYaml } from './schema.js'

/** Hands back a basename unique within `taken`, appending -2, -3, … as needed. */
function uniqueName(base: string, taken: Set<string>): string {
  let candidate = base
  let n = 2
  while (taken.has(candidate)) {
    candidate = `${base}-${n}`
    n++
  }
  taken.add(candidate)
  return candidate
}

async function writeNodes(dir: string, nodes: TreeNode[]): Promise<number> {
  await fs.mkdir(dir, { recursive: true })
  const taken = new Set<string>()
  let written = 0

  for (const [index, node] of nodes.entries()) {
    const base = uniqueName(slugify(node.name), taken)

    if (node.kind === 'folder') {
      const child = path.join(dir, base)
      written += await writeNodes(child, node.children)
      // Only worth a metadata file when the slug lost information.
      if (base !== node.name || node.seq !== index) {
        await fs.writeFile(
          path.join(child, FOLDER_FILE),
          `${collectionMetaToYaml({
            name: node.name,
            headers: [],
            auth: { type: 'none' },
            variables: [],
            scripts: {}
          }).trimEnd()}\nseq: ${index}\n`,
          'utf8'
        )
      }
      continue
    }

    const filePath = path.join(dir, `${base}.yaml`)
    await fs.writeFile(filePath, requestToYaml({ ...node, filePath, id: filePath, seq: index }), 'utf8')
    written++
  }

  return written
}

export interface WriteResult {
  rootDir: string
  requestsWritten: number
}

export async function writeCollection(
  rootDir: string,
  collection: Collection
): Promise<WriteResult> {
  await fs.mkdir(rootDir, { recursive: true })

  await saveCollectionMeta(rootDir, {
    name: collection.name,
    headers: collection.headers,
    auth: collection.auth,
    variables: collection.variables,
    scripts: collection.scripts
  })

  const requestsWritten = await writeNodes(rootDir, collection.children)

  await fs.mkdir(path.join(rootDir, ENV_DIR), { recursive: true })
  const gitignore = path.join(rootDir, '.gitignore')
  try {
    await fs.access(gitignore)
  } catch {
    await fs.writeFile(gitignore, `${ENV_DIR}/*.local.yaml\n`, 'utf8')
  }

  return { rootDir, requestsWritten }
}

/**
 * Writes an environment into a collection.
 *
 * An environment carrying secrets is split: names go into the committed file
 * with empty values, real values into the gitignored `.local.yaml` beside it.
 * That way a team shares the shape of an environment without its credentials.
 */
export async function writeEnvironment(
  rootDir: string,
  env: Environment
): Promise<string[]> {
  const dir = path.join(rootDir, ENV_DIR)
  await fs.mkdir(dir, { recursive: true })

  const base = slugify(env.name)
  const written: string[] = []

  const secrets = env.values.filter((v) => v.secret)
  const publicValues = env.values.map((v) => (v.secret ? { ...v, value: '' } : v))

  const sharedPath = path.join(dir, `${base}.yaml`)
  await fs.writeFile(
    sharedPath,
    environmentToYaml({ ...env, filePath: sharedPath, values: publicValues, local: false }),
    'utf8'
  )
  written.push(sharedPath)

  if (secrets.length > 0) {
    const localPath = path.join(dir, `${base}.local.yaml`)
    await fs.writeFile(
      localPath,
      environmentToYaml({ ...env, filePath: localPath, values: secrets, local: true }),
      'utf8'
    )
    written.push(localPath)
  }

  return written
}
