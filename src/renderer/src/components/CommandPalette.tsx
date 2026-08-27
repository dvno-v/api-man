/**
 * Ctrl/Cmd-K: jump to any request, or run an action, without leaving the
 * keyboard. Matching is subsequence-based, so "guse" finds "Get User".
 */
import { useEffect, useMemo, useRef, useState } from 'react'
import type { RequestNode, TreeNode } from '@shared/types.js'
import { useStore } from '../state/store.js'
import Icon, { type IconName } from './Icon.js'

interface Command {
  id: string
  label: string
  /** Folder path or shortcut hint, shown to the right. */
  detail?: string
  icon: IconName
  method?: string
  run: () => void
}

/**
 * Scores `text` against `query`, matching characters in order but not
 * necessarily adjacently. Higher is better; -1 means no match.
 */
export function fuzzyScore(text: string, query: string): number {
  if (!query) return 0

  const haystack = text.toLowerCase()
  const needle = query.toLowerCase()

  let score = 0
  let from = 0
  let previous = -2

  for (const char of needle) {
    const at = haystack.indexOf(char, from)
    if (at === -1) return -1

    // Reward consecutive characters and matches at a word boundary.
    if (at === previous + 1) score += 8
    else score += 1
    if (at === 0 || /[\s/_.-]/.test(haystack[at - 1] ?? '')) score += 5

    previous = at
    from = at + 1
  }

  // Prefer shorter names when the match is otherwise equal.
  return score + Math.max(0, 20 - text.length) / 10
}

function flatten(nodes: TreeNode[], trail: string[] = []): { request: RequestNode; path: string }[] {
  return nodes.flatMap((node) =>
    node.kind === 'folder'
      ? flatten(node.children, [...trail, node.name])
      : [{ request: node, path: trail.join(' / ') }]
  )
}

interface Props {
  onClose: () => void
  onOpenEnvironments: () => void
  onOpenCollection: () => void
  onOpenSettings: () => void
}

export default function CommandPalette({
  onClose,
  onOpenEnvironments,
  onOpenCollection,
  onOpenSettings
}: Props): JSX.Element {
  const store = useStore()
  const [query, setQuery] = useState('')
  const [cursor, setCursor] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const listRef = useRef<HTMLUListElement>(null)

  useEffect(() => {
    input.current?.focus()
  }, [])

  const commands = useMemo<Command[]>(() => {
    const { collection } = store
    if (!collection) return []

    const requests = flatten(collection.children).map(({ request, path }) => ({
      id: request.id,
      label: request.name,
      ...(path ? { detail: path } : {}),
      icon: 'file' as IconName,
      method: request.method,
      run: () => {
        store.openRequest(request)
        onClose()
      }
    }))

    const actions: Command[] = [
      {
        id: 'action:new-request',
        label: 'New request',
        icon: 'plus',
        run: () => {
          onClose()
          void store
            .askText({ title: 'New request', defaultValue: 'New Request' })
            .then((name) => {
              if (name) void store.createRequest(collection.rootDir, name)
            })
        }
      },
      {
        id: 'action:new-folder',
        label: 'New folder',
        icon: 'folder-plus',
        run: () => {
          onClose()
          void store.askText({ title: 'New folder', defaultValue: 'New Folder' }).then((name) => {
            if (name) void store.createFolder(collection.rootDir, name)
          })
        }
      },
      {
        id: 'action:run-all',
        label: 'Run every request',
        icon: 'play',
        run: () => {
          onClose()
          void store.runFolder(collection.rootDir)
        }
      },
      {
        id: 'action:environments',
        label: 'Manage environments',
        icon: 'globe',
        run: () => {
          onClose()
          onOpenEnvironments()
        }
      },
      {
        id: 'action:collection',
        label: 'Collection settings',
        icon: 'box',
        run: () => {
          onClose()
          onOpenCollection()
        }
      },
      {
        id: 'action:import',
        label: 'Import a Postman collection',
        icon: 'import',
        run: () => {
          onClose()
          void store.importPostman()
        }
      },
      {
        id: 'action:export',
        label: 'Export as a Postman collection',
        icon: 'export',
        run: () => {
          onClose()
          void store.exportPostman()
        }
      },
      {
        id: 'action:refresh',
        label: 'Reload from disk',
        icon: 'refresh',
        run: () => {
          onClose()
          void store.refresh()
        }
      },
      {
        id: 'action:settings',
        label: 'Settings',
        icon: 'settings',
        run: () => {
          onClose()
          onOpenSettings()
        }
      }
    ]

    return [...requests, ...actions]
  }, [store, onClose, onOpenEnvironments, onOpenCollection, onOpenSettings])

  const results = useMemo(() => {
    if (!query.trim()) return commands.slice(0, 40)

    return commands
      .map((command) => ({
        command,
        score: Math.max(
          fuzzyScore(command.label, query),
          command.detail ? fuzzyScore(`${command.detail} ${command.label}`, query) - 2 : -1
        )
      }))
      .filter((row) => row.score >= 0)
      .sort((a, b) => b.score - a.score)
      .slice(0, 40)
      .map((row) => row.command)
  }, [commands, query])

  // Keep the highlighted row in range as the result set changes.
  useEffect(() => setCursor(0), [query])

  useEffect(() => {
    listRef.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [cursor, results])

  const choose = (index: number): void => {
    results[index]?.run()
  }

  return (
    <div className="modal-backdrop palette-backdrop" onClick={onClose}>
      <div className="palette" onClick={(e) => e.stopPropagation()} role="dialog" aria-label="Command palette">
        <div className="palette-input">
          <Icon name="search" size={15} />
          <input
            ref={input}
            value={query}
            placeholder="Go to a request, or run a command"
            spellCheck={false}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown') {
                e.preventDefault()
                setCursor((c) => Math.min(results.length - 1, c + 1))
              } else if (e.key === 'ArrowUp') {
                e.preventDefault()
                setCursor((c) => Math.max(0, c - 1))
              } else if (e.key === 'Enter') {
                e.preventDefault()
                choose(cursor)
              } else if (e.key === 'Escape') {
                e.preventDefault()
                onClose()
              }
            }}
          />
          <kbd>esc</kbd>
        </div>

        {results.length === 0 ? (
          <p className="palette-empty">Nothing matches “{query}”.</p>
        ) : (
          <ul className="palette-list" ref={listRef}>
            {results.map((command, index) => (
              <li
                key={command.id}
                data-active={index === cursor}
                className={index === cursor ? 'active' : ''}
                onMouseEnter={() => setCursor(index)}
                onClick={() => choose(index)}
              >
                {command.method ? (
                  <span className={`method method-${command.method.toLowerCase()}`}>
                    {command.method}
                  </span>
                ) : (
                  <span className="palette-icon">
                    <Icon name={command.icon} size={14} />
                  </span>
                )}
                <span className="palette-label">{command.label}</span>
                {command.detail && <span className="palette-detail">{command.detail}</span>}
              </li>
            ))}
          </ul>
        )}

        <footer className="palette-foot">
          <span>
            <kbd>↑</kbd>
            <kbd>↓</kbd> navigate
          </span>
          <span>
            <kbd>↵</kbd> open
          </span>
        </footer>
      </div>
    </div>
  )
}
