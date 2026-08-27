/** The collection tree, with search, context menus, and inline actions. */
import { useMemo, useState } from 'react'
import type { FolderNode, RequestNode, TreeNode } from '@shared/types.js'
import { useStore } from '../state/store.js'
import Icon from './Icon.js'
import ContextMenu, { type MenuItem, type MenuState } from './ContextMenu.js'

function matches(node: TreeNode, filter: string): boolean {
  if (!filter) return true
  const needle = filter.toLowerCase()
  if (node.name.toLowerCase().includes(needle)) return true
  if (node.kind === 'request') return node.url.toLowerCase().includes(needle)
  return node.children.some((child) => matches(child, filter))
}

function countRequests(nodes: TreeNode[]): number {
  return nodes.reduce((n, node) => n + (node.kind === 'request' ? 1 : countRequests(node.children)), 0)
}

interface ItemProps {
  node: TreeNode
  depth: number
  filter: string
  onMenu: (state: MenuState) => void
}

function TreeItem({ node, depth, filter, onMenu }: ItemProps): JSX.Element | null {
  const store = useStore()
  const activeId = useStore((s) => s.activeId)
  const runningFolder = useStore((s) => s.runningFolder)
  const [collapsed, setCollapsed] = useState(false)

  if (!matches(node, filter)) return null

  // Indent guides are drawn as a padded box so they line up with the chevron.
  const indent = { paddingLeft: `${depth * 13 + 8}px` } as const

  if (node.kind === 'folder') {
    const folder = node as FolderNode
    // A search should reveal what it matched rather than leave it folded away.
    const expanded = filter ? true : !collapsed

    const items: MenuItem[] = [
      {
        label: 'New request',
        icon: 'plus',
        run: () =>
          void store
            .askText({ title: 'New request', message: `In ${folder.name}`, defaultValue: 'New Request' })
            .then((name) => name && void store.createRequest(folder.dirPath, name))
      },
      {
        label: 'New folder',
        icon: 'folder-plus',
        run: () =>
          void store
            .askText({ title: 'New folder', message: `In ${folder.name}`, defaultValue: 'New Folder' })
            .then((name) => name && void store.createFolder(folder.dirPath, name))
      },
      { separator: true, label: '' },
      { label: 'Run folder', icon: 'play', run: () => void store.runFolder(folder.dirPath) },
      { separator: true, label: '' },
      {
        label: 'Delete folder',
        icon: 'trash',
        danger: true,
        run: () =>
          void store
            .askConfirm({
              title: 'Delete folder',
              message: `"${folder.name}" and every request inside it will be deleted from disk.`,
              confirmLabel: 'Delete',
              danger: true
            })
            .then((yes) => yes && void store.remove(folder.dirPath))
      }
    ]

    return (
      <>
        <div
          className="tree-row folder"
          style={indent}
          onClick={() => setCollapsed((c) => !c)}
          onContextMenu={(e) => {
            e.preventDefault()
            onMenu({ x: e.clientX, y: e.clientY, items })
          }}
        >
          <span className="chevron">
            <Icon name={expanded ? 'chevron-down' : 'chevron-right'} size={12} />
          </span>
          <span className="tree-icon">
            <Icon name="folder" size={14} />
          </span>
          <span className="tree-name">{folder.name}</span>
          <span className="tree-actions" onClick={(e) => e.stopPropagation()}>
            <button
              className="icon-button"
              title="Run every request in this folder"
              disabled={runningFolder === folder.dirPath}
              onClick={() => void store.runFolder(folder.dirPath)}
            >
              <Icon name="play" size={11} />
            </button>
            <button
              className="icon-button"
              title="More"
              onClick={(e) => {
                const box = e.currentTarget.getBoundingClientRect()
                onMenu({ x: box.left, y: box.bottom + 4, items })
              }}
            >
              <Icon name="more" size={13} />
            </button>
          </span>
        </div>

        {expanded && (
          <div className="tree-children">
            {folder.children.map((child) => (
              <TreeItem
                key={child.id}
                node={child}
                depth={depth + 1}
                filter={filter}
                onMenu={onMenu}
              />
            ))}
          </div>
        )}
      </>
    )
  }

  const request = node as RequestNode
  const items: MenuItem[] = [
    { label: 'Open', icon: 'file', run: () => store.openRequest(request) },
    {
      label: 'Rename',
      icon: 'edit',
      run: () =>
        void store
          .askText({ title: 'Rename request', defaultValue: request.name, confirmLabel: 'Rename' })
          .then((name) => name && void store.renameRequest(request.id, name))
    },
    { separator: true, label: '' },
    {
      label: 'Copy URL',
      icon: 'copy',
      run: () => void navigator.clipboard.writeText(request.url).catch(() => {})
    },
    { separator: true, label: '' },
    {
      label: 'Delete request',
      icon: 'trash',
      danger: true,
      run: () =>
        void store
          .askConfirm({
            title: 'Delete request',
            message: `"${request.name}" will be deleted from disk.`,
            confirmLabel: 'Delete',
            danger: true
          })
          .then((yes) => yes && void store.remove(request.filePath))
    }
  ]

  return (
    <div
      className={`tree-row request ${activeId === request.id ? 'active' : ''}`}
      style={indent}
      onClick={() => store.openRequest(request)}
      onContextMenu={(e) => {
        e.preventDefault()
        onMenu({ x: e.clientX, y: e.clientY, items })
      }}
    >
      <span className={`method method-${request.method.toLowerCase()}`}>{request.method}</span>
      <span className="tree-name">{request.name}</span>
      <span className="tree-actions" onClick={(e) => e.stopPropagation()}>
        <button
          className="icon-button"
          title="More"
          onClick={(e) => {
            const box = e.currentTarget.getBoundingClientRect()
            onMenu({ x: box.left, y: box.bottom + 4, items })
          }}
        >
          <Icon name="more" size={13} />
        </button>
      </span>
    </div>
  )
}

export default function Sidebar(): JSX.Element {
  const store = useStore()
  const collection = useStore((s) => s.collection)
  const runningFolder = useStore((s) => s.runningFolder)

  const [filter, setFilter] = useState('')
  const [menu, setMenu] = useState<MenuState | null>(null)

  const total = useMemo(() => (collection ? countRequests(collection.children) : 0), [collection])

  if (!collection) {
    return (
      <aside className="sidebar">
        <div className="sidebar-blank">
          <Icon name="box" size={22} />
          <p>No collection open</p>
          <button className="ghost-button" onClick={() => void store.openWorkspace()}>
            Open a folder
          </button>
        </div>
      </aside>
    )
  }

  const newRequest = (): void => {
    void store
      .askText({ title: 'New request', message: `In ${collection.name}`, defaultValue: 'New Request' })
      .then((name) => name && void store.createRequest(collection.rootDir, name))
  }

  const newFolder = (): void => {
    void store
      .askText({ title: 'New folder', message: `In ${collection.name}`, defaultValue: 'New Folder' })
      .then((name) => name && void store.createFolder(collection.rootDir, name))
  }

  return (
    <aside className="sidebar">
      <div className="sidebar-search">
        <Icon name="search" size={13} />
        <input
          className="search-input"
          value={filter}
          placeholder="Filter requests"
          spellCheck={false}
          onChange={(e) => setFilter(e.target.value)}
        />
        {filter && (
          <button className="icon-button" onClick={() => setFilter('')} title="Clear filter">
            <Icon name="x" size={12} />
          </button>
        )}
      </div>

      <div className="sidebar-toolbar">
        <button className="tool-button" onClick={newRequest} title="New request">
          <Icon name="plus" size={14} />
          <span>Request</span>
        </button>
        <button className="tool-button" onClick={newFolder} title="New folder">
          <Icon name="folder-plus" size={14} />
          <span>Folder</span>
        </button>
        <span className="spacer" />
        <button
          className="icon-button"
          title="Run every request"
          disabled={runningFolder === collection.rootDir || total === 0}
          onClick={() => void store.runFolder(collection.rootDir)}
        >
          <Icon name="play" size={12} />
        </button>
        <button
          className="icon-button"
          title="Reload from disk"
          onClick={() => void store.refresh()}
        >
          <Icon name="refresh" size={14} />
        </button>
      </div>

      <div className="tree">
        {collection.children.length === 0 ? (
          <div className="tree-blank">
            <Icon name="layers" size={20} />
            <p>Nothing here yet.</p>
            <button className="ghost-button" onClick={newRequest}>
              Create a request
            </button>
            <button className="ghost-button" onClick={() => void store.importPostman()}>
              Import from Postman
            </button>
          </div>
        ) : (
          collection.children.map((node) => (
            <TreeItem key={node.id} node={node} depth={0} filter={filter} onMenu={setMenu} />
          ))
        )}
      </div>

      <div className="sidebar-status">
        <span>
          {total} request{total === 1 ? '' : 's'}
        </span>
        <span className="spacer" />
        <button className="link-button" onClick={() => void store.importPostman()}>
          Import
        </button>
        <button className="link-button" onClick={() => void store.exportPostman()}>
          Export
        </button>
      </div>

      {menu && <ContextMenu state={menu} onClose={() => setMenu(null)} />}
    </aside>
  )
}
