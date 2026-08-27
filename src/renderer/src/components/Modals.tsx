/** Environment manager, collection settings, and app settings. */
import { useEffect, useState } from 'react'
import type { Auth, AuthType, Collection, Environment, RequestSettings } from '@shared/types.js'
import { useStore } from '../state/store.js'
import KeyValueEditor from './KeyValueEditor.js'
import CodeEditor from './CodeEditor.js'

interface ShellProps {
  title: string
  onClose: () => void
  children: React.ReactNode
  footer?: React.ReactNode
}

export function Modal({ title, onClose, children, footer }: ShellProps): JSX.Element {
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <header className="modal-head">
          <h3>{title}</h3>
          <button className="icon-button" onClick={onClose} title="Close">
            ×
          </button>
        </header>
        <div className="modal-body">{children}</div>
        {footer && <footer className="modal-foot">{footer}</footer>}
      </div>
    </div>
  )
}

export function EnvironmentsModal({ onClose }: { onClose: () => void }): JSX.Element {
  const environments = useStore((s) => s.environments)
  const collection = useStore((s) => s.collection)
  const saveEnvironment = useStore((s) => s.saveEnvironment)
  const removeEnvironment = useStore((s) => s.removeEnvironment)
  const importEnv = useStore((s) => s.importPostmanEnvironment)
  const exportEnv = useStore((s) => s.exportPostmanEnvironment)
  const askText = useStore((s) => s.askText)
  const askConfirm = useStore((s) => s.askConfirm)

  const [selected, setSelected] = useState(environments[0]?.filePath ?? '')
  const current = environments.find((e) => e.filePath === selected) ?? environments[0]

  const createEnvironment = (): void => {
    if (!collection) return
    void askText({
      title: 'New environment',
      message: 'Names like dev, staging, prod work well.',
      defaultValue: 'dev'
    }).then((name) => {
      if (!name) return
      const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, '-')
      const filePath = `${collection.rootDir}/environments/${slug}.yaml`
      void saveEnvironment({ name, filePath, values: [], local: false })
      setSelected(filePath)
    })
  }

  return (
    <Modal
      title="Environments"
      onClose={onClose}
      footer={
        <>
          <button className="ghost-button" onClick={createEnvironment}>
            + New
          </button>
          <button className="ghost-button" onClick={() => void importEnv()}>
            Import from Postman
          </button>
          {current && (
            <button className="ghost-button" onClick={() => void exportEnv(current)}>
              Export to Postman
            </button>
          )}
          <span className="spacer" />
          {current && (
            <button
              className="ghost-button danger"
              onClick={() => {
                void askConfirm({
                  title: 'Delete environment',
                  message: `"${current.name}" will be deleted from disk.`,
                  confirmLabel: 'Delete',
                  danger: true
                }).then((yes) => {
                  if (!yes) return
                  void removeEnvironment(current.filePath)
                  setSelected('')
                })
              }}
            >
              Delete
            </button>
          )}
        </>
      }
    >
      {environments.length === 0 ? (
        <p className="hint">
          No environments yet. Create one, or import a Postman environment export.
        </p>
      ) : (
        <>
          <div className="env-tabs">
            {environments.map((env) => (
              <button
                key={env.filePath}
                className={`tab ${current?.filePath === env.filePath ? 'active' : ''}`}
                onClick={() => setSelected(env.filePath)}
              >
                {env.name}
                {env.local && <span className="tab-count" title="Has a local, gitignored file">local</span>}
              </button>
            ))}
          </div>

          {current && (
            <>
              <p className="hint">
                Values marked secret (●) are written to{' '}
                <code>{current.name.toLowerCase()}.local.yaml</code>, which the collection&apos;s
                .gitignore excludes. Everything else is committed.
              </p>
              <KeyValueEditor
                rows={current.values}
                onChange={(values) => void saveEnvironment({ ...current, values })}
                nameLabel="Variable"
                allowSecret
                maskSecrets
              />
            </>
          )}
        </>
      )}
    </Modal>
  )
}

export function CollectionModal({ onClose }: { onClose: () => void }): JSX.Element {
  const collection = useStore((s) => s.collection) as Collection
  const save = useStore((s) => s.saveCollectionMeta)
  const exportPostman = useStore((s) => s.exportPostman)
  const [tab, setTab] = useState<'variables' | 'headers' | 'auth' | 'scripts'>('variables')

  return (
    <Modal
      title={`Collection · ${collection.name}`}
      onClose={onClose}
      footer={
        <>
          <span className="path">{collection.rootDir}</span>
          <span className="spacer" />
          <button className="ghost-button" onClick={() => void exportPostman()}>
            Export to Postman
          </button>
        </>
      }
    >
      <div className="env-tabs">
        {(['variables', 'headers', 'auth', 'scripts'] as const).map((name) => (
          <button
            key={name}
            className={`tab ${tab === name ? 'active' : ''}`}
            onClick={() => setTab(name)}
          >
            {name[0]?.toUpperCase()}
            {name.slice(1)}
          </button>
        ))}
      </div>

      {tab === 'variables' && (
        <>
          <p className="hint">
            Defaults for the whole collection. An environment of the same name wins.
          </p>
          <KeyValueEditor
            rows={collection.variables}
            onChange={(variables) => void save({ variables })}
            nameLabel="Variable"
          />
        </>
      )}

      {tab === 'headers' && (
        <>
          <p className="hint">Sent with every request, unless the request sets the same header.</p>
          <KeyValueEditor
            rows={collection.headers}
            onChange={(headers) => void save({ headers })}
            nameLabel="Header"
          />
        </>
      )}

      {tab === 'auth' && (
        <CollectionAuth auth={collection.auth} onChange={(auth) => void save({ auth })} />
      )}

      {tab === 'scripts' && (
        <div className="scripts">
          <div className="script-block">
            <header>
              <h4>Pre-request</h4>
              <p>Runs before any request that has no pre-request script of its own.</p>
            </header>
            <CodeEditor
              value={collection.scripts.pre ?? ''}
              language="javascript"
              height={160}
              onChange={(pre) => void save({ scripts: { ...collection.scripts, pre } })}
            />
          </div>
          <div className="script-block">
            <header>
              <h4>Post-response</h4>
              <p>Runs after any request that has no post-response script of its own.</p>
            </header>
            <CodeEditor
              value={collection.scripts.post ?? ''}
              language="javascript"
              height={160}
              onChange={(post) => void save({ scripts: { ...collection.scripts, post } })}
            />
          </div>
        </div>
      )}
    </Modal>
  )
}

function CollectionAuth({
  auth,
  onChange
}: {
  auth: Auth
  onChange: (auth: Auth) => void
}): JSX.Element {
  const types: { value: AuthType; label: string }[] = [
    { value: 'none', label: 'None' },
    { value: 'bearer', label: 'Bearer token' },
    { value: 'basic', label: 'Basic' },
    { value: 'apikey', label: 'API key' }
  ]

  return (
    <div className="auth-tab">
      <label className="field">
        <span>Type</span>
        <select
          className="select"
          value={auth.type === 'inherit' ? 'none' : auth.type}
          onChange={(e) => onChange({ ...auth, type: e.target.value as AuthType })}
        >
          {types.map((option) => (
            <option key={option.value} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>
      </label>

      {auth.type === 'bearer' && (
        <label className="field">
          <span>Token</span>
          <input
            className="text-input"
            value={auth.token ?? ''}
            spellCheck={false}
            placeholder="{{token}}"
            onChange={(e) => onChange({ ...auth, token: e.target.value })}
          />
        </label>
      )}

      {auth.type === 'basic' && (
        <>
          <label className="field">
            <span>Username</span>
            <input
              className="text-input"
              value={auth.username ?? ''}
              onChange={(e) => onChange({ ...auth, username: e.target.value })}
            />
          </label>
          <label className="field">
            <span>Password</span>
            <input
              className="text-input"
              type="password"
              value={auth.password ?? ''}
              onChange={(e) => onChange({ ...auth, password: e.target.value })}
            />
          </label>
        </>
      )}

      {auth.type === 'apikey' && (
        <>
          <label className="field">
            <span>Key</span>
            <input
              className="text-input"
              value={auth.key ?? ''}
              onChange={(e) => onChange({ ...auth, key: e.target.value })}
            />
          </label>
          <label className="field">
            <span>Value</span>
            <input
              className="text-input"
              value={auth.value ?? ''}
              placeholder="{{apiKey}}"
              onChange={(e) => onChange({ ...auth, value: e.target.value })}
            />
          </label>
        </>
      )}

      <p className="hint">
        Credentials written here land in <code>collection.yaml</code>, which is committed. Point
        them at a variable and keep the value in a local environment file.
      </p>
    </div>
  )
}

export function SettingsModal({ onClose }: { onClose: () => void }): JSX.Element {
  const settings = useStore((s) => s.settings)
  const setSettings = useStore((s) => s.setSettings)

  const patch = (changes: Partial<RequestSettings>): void => {
    void setSettings({ ...settings, ...changes })
  }

  return (
    <Modal title="Settings" onClose={onClose}>
      <label className="field">
        <span>Timeout (ms)</span>
        <input
          className="text-input"
          type="number"
          min={100}
          step={500}
          value={settings.timeoutMs}
          onChange={(e) => patch({ timeoutMs: Math.max(100, Number(e.target.value) || 100) })}
        />
      </label>

      <label className="field checkbox">
        <input
          type="checkbox"
          checked={settings.followRedirects}
          onChange={(e) => patch({ followRedirects: e.target.checked })}
        />
        <span>Follow redirects</span>
      </label>

      <label className="field">
        <span>Max redirects</span>
        <input
          className="text-input"
          type="number"
          min={0}
          max={50}
          value={settings.maxRedirects}
          disabled={!settings.followRedirects}
          onChange={(e) => patch({ maxRedirects: Math.max(0, Number(e.target.value) || 0) })}
        />
      </label>

      <label className="field checkbox">
        <input
          type="checkbox"
          checked={settings.validateTls}
          onChange={(e) => patch({ validateTls: e.target.checked })}
        />
        <span>Validate TLS certificates</span>
      </label>
      {!settings.validateTls && (
        <p className="warning-strip">
          Certificate validation is off. Responses can be intercepted or forged — turn this back on
          once you are done with the self-signed environment.
        </p>
      )}
    </Modal>
  )
}

export function EnvironmentBadge({ env }: { env?: Environment }): JSX.Element | null {
  if (!env) return null
  return <span className="badge">{env.name}</span>
}
