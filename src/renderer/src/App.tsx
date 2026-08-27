import { useCallback, useEffect, useState } from 'react'
import { isDirty, useStore } from './state/store.js'
import { useTheme } from './state/theme.js'
import Sidebar from './components/Sidebar.js'
import TopBar, { type SplitDirection } from './components/TopBar.js'
import RequestPane from './components/RequestPane.js'
import ResponsePane from './components/ResponsePane.js'
import CommandPalette from './components/CommandPalette.js'
import { CollectionModal, EnvironmentsModal, SettingsModal } from './components/Modals.js'
import Dialog from './components/Dialog.js'
import Splitter, { usePaneSize } from './components/Splitter.js'
import Icon from './components/Icon.js'

type Overlay = 'environments' | 'collection' | 'settings' | 'palette' | null

/** Remembers a small value under `key`, tolerating storage being unavailable. */
function useStored<T extends string>(key: string, fallback: T): [T, (value: T) => void] {
  const [value, setValue] = useState<T>(() => {
    try {
      return (localStorage.getItem(key) as T | null) ?? fallback
    } catch {
      return fallback
    }
  })

  return [
    value,
    (next: T) => {
      setValue(next)
      try {
        localStorage.setItem(key, next)
      } catch {
        // Not remembering the preference is survivable.
      }
    }
  ]
}

export default function App(): JSX.Element {
  const store = useStore()
  const [overlay, setOverlay] = useState<Overlay>(null)
  const [theme, setTheme] = useTheme()
  const [split, setSplit] = useStored<SplitDirection>('apiman.split', 'columns')

  const [sidebarWidth, resizeSidebar, resetSidebar] = usePaneSize(
    'apiman.sidebarWidth',
    258,
    190,
    520
  )
  const [requestSize, resizeRequest, resetRequest] = usePaneSize(
    split === 'columns' ? 'apiman.requestWidth' : 'apiman.requestHeight',
    split === 'columns' ? 680 : 320,
    160,
    1400
  )

  const { ready, boot, refresh, collection, openIds, activeId, drafts, responses, sending } = store

  useEffect(() => {
    void boot()
  }, [boot])

  // Keep the tree in step with the filesystem: a git pull or an editor save
  // should show up without the user asking.
  useEffect(() => window.apiman.onTreeChanged(() => void refresh()), [refresh])

  // Results stream in during a folder run so the UI is not frozen until the end.
  useEffect(
    () =>
      window.apiman.onRunProgress((result) => {
        useStore.setState((s) => ({ responses: { ...s.responses, [result.requestId]: result } }))
      }),
    []
  )

  const closeOverlay = useCallback(() => setOverlay(null), [])

  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      const mod = e.ctrlKey || e.metaKey
      if (mod && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setOverlay((current) => (current === 'palette' ? null : 'palette'))
      }
      if (mod && e.key.toLowerCase() === 'p' && !e.shiftKey) {
        e.preventDefault()
        setOverlay('palette')
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  useEffect(() => {
    const handlers: Record<string, () => void> = {
      'menu:open-collection': () => void store.openWorkspace(),
      'menu:import-postman': () => void store.importPostman(),
      'menu:export-postman': () => void store.exportPostman(),
      'menu:save': () => void store.saveActive(),
      'menu:send': () => {
        if (store.activeId) void store.send(store.activeId)
      },
      'menu:run-folder': () => {
        if (store.collection) void store.runFolder(store.collection.rootDir)
      },
      'menu:new-request': () => {
        const { collection: open } = store
        if (!open) return
        void store
          .askText({ title: 'New request', defaultValue: 'New Request' })
          .then((name) => name && void store.createRequest(open.rootDir, name))
      }
    }

    const entries = Object.entries(handlers)
    for (const [event, handler] of entries) window.addEventListener(event, handler)
    return () => {
      for (const [event, handler] of entries) window.removeEventListener(event, handler)
    }
  }, [store])

  const active = activeId ? drafts[activeId] : undefined

  if (!ready) {
    return (
      <div className="boot">
        <span className="brand-mark boot-mark">
          <Icon name="send" size={16} />
        </span>
      </div>
    )
  }

  return (
    <div className="app">
      <TopBar
        theme={theme}
        onThemeChange={setTheme}
        split={split}
        onSplitChange={setSplit}
        onOpenEnvironments={() => setOverlay('environments')}
        onOpenCollection={() => setOverlay('collection')}
        onOpenSettings={() => setOverlay('settings')}
        onOpenPalette={() => setOverlay('palette')}
      />

      <div className="body" style={{ gridTemplateColumns: `${sidebarWidth}px auto 1fr` }}>
        <Sidebar />

        <Splitter
          orientation="vertical"
          label="Resize sidebar"
          onDrag={resizeSidebar}
          onReset={resetSidebar}
        />

        <main className="main">
          {!collection ? (
            <Welcome />
          ) : (
            <>
              <div className="tab-strip">
                {openIds.map((id) => {
                  const request = drafts[id]
                  if (!request) return null
                  return (
                    <div
                      key={id}
                      className={`open-tab ${activeId === id ? 'active' : ''}`}
                      onClick={() => store.setActive(id)}
                    >
                      <span className={`method method-${request.method.toLowerCase()}`}>
                        {request.method}
                      </span>
                      <span className="open-tab-name">{request.name}</span>
                      {isDirty(store, id) && <span className="dirty-dot" title="Unsaved changes" />}
                      <button
                        className="icon-button"
                        title="Close tab"
                        onClick={(e) => {
                          e.stopPropagation()
                          if (!isDirty(store, id)) {
                            store.closeRequest(id)
                            return
                          }
                          void store
                            .askConfirm({
                              title: 'Discard changes',
                              message: `"${request.name}" has unsaved edits.`,
                              confirmLabel: 'Discard',
                              danger: true
                            })
                            .then((yes) => yes && store.closeRequest(id))
                        }}
                      >
                        <Icon name="x" size={12} />
                      </button>
                    </div>
                  )
                })}
              </div>

              {active ? (
                <>
                  <div className="request-actions">
                    <input
                      className="name-input"
                      value={active.name}
                      onChange={(e) => store.edit(active.id, { name: e.target.value })}
                      onBlur={(e) => {
                        const saved = store.saved[active.id]
                        // Renaming moves the file, so only once the user is done typing.
                        if (saved && e.target.value !== saved.name && e.target.value.trim()) {
                          void store.renameRequest(active.id, e.target.value.trim())
                        }
                      }}
                    />
                    <span className="spacer" />
                    {isDirty(store, active.id) ? (
                      <>
                        <button className="ghost-button" onClick={() => store.revert(active.id)}>
                          Revert
                        </button>
                        <button
                          className="ghost-button accent"
                          onClick={() => void store.save(active.id)}
                        >
                          Save
                        </button>
                      </>
                    ) : (
                      <span className="save-state">
                        <Icon name="check" size={12} /> Saved
                      </span>
                    )}
                  </div>

                  <div
                    className={`panes panes-${split}`}
                    style={
                      split === 'columns'
                        ? { gridTemplateColumns: `${requestSize}px auto minmax(0, 1fr)` }
                        : { gridTemplateRows: `${requestSize}px auto minmax(0, 1fr)` }
                    }
                  >
                    <RequestPane request={active} />
                    <Splitter
                      orientation={split === 'columns' ? 'vertical' : 'horizontal'}
                      label="Resize request pane"
                      onDrag={resizeRequest}
                      onReset={resetRequest}
                    />
                    <ResponsePane
                      result={responses[active.id]}
                      sending={sending[active.id] ?? false}
                    />
                  </div>
                </>
              ) : (
                <NoTabOpen onOpenPalette={() => setOverlay('palette')} />
              )}
            </>
          )}
        </main>
      </div>

      <Dialog />

      {overlay === 'environments' && <EnvironmentsModal onClose={closeOverlay} />}
      {overlay === 'collection' && collection && <CollectionModal onClose={closeOverlay} />}
      {overlay === 'settings' && <SettingsModal onClose={closeOverlay} />}
      {overlay === 'palette' && (
        <CommandPalette
          onClose={closeOverlay}
          onOpenEnvironments={() => setOverlay('environments')}
          onOpenCollection={() => setOverlay('collection')}
          onOpenSettings={() => setOverlay('settings')}
        />
      )}

      <Toasts />
    </div>
  )
}

function Toasts(): JSX.Element {
  const toasts = useStore((s) => s.toasts)
  const dismiss = useStore((s) => s.dismiss)

  return (
    <div className="toasts">
      {toasts.map((toast) => (
        <div key={toast.id} className={`toast ${toast.kind}`} onClick={() => dismiss(toast.id)}>
          <Icon
            name={toast.kind === 'error' ? 'alert' : toast.kind === 'success' ? 'check' : 'globe'}
            size={14}
          />
          <div className="toast-body">
            <span>{toast.text}</span>
            {toast.detail && <pre className="toast-detail">{toast.detail}</pre>}
          </div>
        </div>
      ))}
    </div>
  )
}

function NoTabOpen({ onOpenPalette }: { onOpenPalette: () => void }): JSX.Element {
  return (
    <div className="empty-main">
      <div className="empty-card">
        <Icon name="file" size={22} />
        <p>No request open</p>
        <button className="ghost-button" onClick={onOpenPalette}>
          <Icon name="search" size={13} /> Find a request
          <kbd>⌘K</kbd>
        </button>
      </div>
    </div>
  )
}

function Welcome(): JSX.Element {
  const store = useStore()
  const workspaces = useStore((s) => s.workspaces)

  return (
    <div className="welcome">
      <div className="welcome-mark">
        <Icon name="send" size={20} />
      </div>
      <h1>api-man</h1>
      <p className="lede">
        Requests live as YAML files in a folder you own. Diff them, review them, commit them.
      </p>

      <div className="welcome-actions">
        <button className="primary-button" onClick={() => void store.importPostman()}>
          <Icon name="import" size={14} /> Import from Postman
        </button>
        <button className="ghost-button" onClick={() => void store.createWorkspace()}>
          <Icon name="plus" size={13} /> New collection
        </button>
        <button className="ghost-button" onClick={() => void store.openWorkspace()}>
          <Icon name="folder" size={13} /> Open a folder
        </button>
      </div>

      {workspaces.length > 0 && (
        <div className="recents">
          <h2>Recent</h2>
          <ul>
            {workspaces.map((workspace) => (
              <li key={workspace.rootDir} onClick={() => void store.loadWorkspace(workspace.rootDir)}>
                <span className="recent-name">
                  <Icon name="box" size={13} />
                  {workspace.name}
                </span>
                <span className="path">{workspace.rootDir}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  )
}
