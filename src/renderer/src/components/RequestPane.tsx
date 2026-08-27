/** The request editor: method, URL, send, and the detail tabs beneath. */
import { useMemo, useState } from 'react'
import type { Auth, AuthType, Body, BodyType, RequestNode } from '@shared/types.js'
import { HTTP_METHODS } from '@shared/types.js'
import { referencedNames } from '@shared/template.js'
import { useStore } from '../state/store.js'
import CodeEditor from './CodeEditor.js'
import Icon, { type IconName } from './Icon.js'
import KeyValueEditor from './KeyValueEditor.js'

type Tab = 'params' | 'headers' | 'body' | 'auth' | 'scripts' | 'tests' | 'docs'

const BODY_TYPES: { value: BodyType; label: string }[] = [
  { value: 'none', label: 'None' },
  { value: 'json', label: 'JSON' },
  { value: 'text', label: 'Text' },
  { value: 'xml', label: 'XML' },
  { value: 'urlencoded', label: 'Form URL-encoded' },
  { value: 'form', label: 'Multipart form' }
]

const AUTH_TYPES: { value: AuthType; label: string }[] = [
  { value: 'inherit', label: 'Inherit from collection' },
  { value: 'none', label: 'None' },
  { value: 'bearer', label: 'Bearer token' },
  { value: 'basic', label: 'Basic' },
  { value: 'apikey', label: 'API key' }
]

const TAB_ICON: Record<Tab, IconName> = {
  params: 'list',
  headers: 'layers',
  body: 'code',
  auth: 'key',
  scripts: 'terminal',
  tests: 'flask',
  docs: 'book'
}

interface Props {
  request: RequestNode
}

export default function RequestPane({ request }: Props): JSX.Element {
  const edit = useStore((s) => s.edit)
  const send = useStore((s) => s.send)
  const cancel = useStore((s) => s.cancel)
  const sending = useStore((s) => s.sending[request.id] ?? false)
  const collection = useStore((s) => s.collection)
  const environments = useStore((s) => s.environments)
  const activeEnv = useStore((s) => s.activeEnv)

  const [tab, setTab] = useState<Tab>('params')

  const patch = (changes: Partial<RequestNode>): void => edit(request.id, changes)

  /** Variables the request mentions that no active scope defines. */
  const unresolved = useMemo(() => {
    const defined = new Set<string>()
    for (const variable of collection?.variables ?? []) {
      if (variable.enabled) defined.add(variable.name)
    }
    const env = environments.find((e) => e.name === activeEnv)
    for (const value of env?.values ?? []) {
      if (value.enabled) defined.add(value.name)
    }

    const used = new Set<string>([
      ...referencedNames(request.url),
      ...request.headers.filter((h) => h.enabled).flatMap((h) => referencedNames(h.value)),
      ...request.params.filter((p) => p.enabled).flatMap((p) => referencedNames(p.value))
    ])

    // `$`-prefixed names are generated at send time, so they are never missing.
    return [...used].filter((name) => !name.startsWith('$') && !defined.has(name))
  }, [request, collection, environments, activeEnv])

  const counts: Record<Tab, number> = {
    params: request.params.filter((p) => p.enabled).length,
    headers: request.headers.filter((h) => h.enabled).length,
    body: request.body.type === 'none' ? 0 : 1,
    auth: request.auth.type === 'inherit' || request.auth.type === 'none' ? 0 : 1,
    scripts: (request.scripts.pre ? 1 : 0) + (request.scripts.post ? 1 : 0),
    tests: request.asserts.length,
    docs: request.docs ? 1 : 0
  }

  return (
    <div className="request-pane">
      <div className="url-bar">
        <div className="url-field">
          <select
            className={`method-select method-${request.method.toLowerCase()}`}
            aria-label="HTTP method"
            value={request.method}
            onChange={(e) => patch({ method: e.target.value as RequestNode['method'] })}
          >
            {HTTP_METHODS.map((method) => (
              <option key={method} value={method}>
                {method}
              </option>
            ))}
          </select>

          <input
            className="url-input"
            value={request.url}
            spellCheck={false}
            placeholder="{{baseUrl}}/path"
            onChange={(e) => patch({ url: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void send(request.id)
            }}
          />
        </div>

        {sending ? (
          <button className="primary-button cancel" onClick={() => void cancel(request.id)}>
            <Icon name="stop" size={12} /> Cancel
          </button>
        ) : (
          <button
            className="primary-button"
            onClick={() => void send(request.id)}
            title="Send request (Ctrl/Cmd+Enter)"
          >
            <Icon name="send" size={13} /> Send
          </button>
        )}
      </div>

      {unresolved.length > 0 && (
        <div className="warning-strip">
          <Icon name="alert" size={13} />
          Undefined variable{unresolved.length > 1 ? 's' : ''}:{' '}
          {unresolved.map((name) => `{{${name}}}`).join(', ')}
          {activeEnv ? '' : ' — no environment is selected.'}
        </div>
      )}

      <nav className="tabs">
        {(['params', 'headers', 'body', 'auth', 'scripts', 'tests', 'docs'] as Tab[]).map((name) => (
          <button
            key={name}
            className={`tab ${tab === name ? 'active' : ''}`}
            onClick={() => setTab(name)}
          >
            <Icon name={TAB_ICON[name]} size={13} />
            <span className="tab-label">
              {name[0]?.toUpperCase()}
              {name.slice(1)}
            </span>
            {counts[name] > 0 && <span className="tab-count">{counts[name]}</span>}
          </button>
        ))}
      </nav>

      <div className="tab-body">
        {tab === 'params' && (
          <KeyValueEditor
            rows={request.params}
            onChange={(params) => patch({ params })}
            nameLabel="Parameter"
          />
        )}

        {tab === 'headers' && (
          <KeyValueEditor
            rows={request.headers}
            onChange={(headers) => patch({ headers })}
            nameLabel="Header"
          />
        )}

        {tab === 'body' && <BodyTab body={request.body} onChange={(body) => patch({ body })} />}

        {tab === 'auth' && <AuthTab auth={request.auth} onChange={(auth) => patch({ auth })} />}

        {tab === 'scripts' && (
          <div className="scripts">
            <div className="script-block">
              <header>
                <h4>Pre-request</h4>
                <p>Runs before the request is built. Set variables here.</p>
              </header>
              <CodeEditor
                value={request.scripts.pre ?? ''}
                language="javascript"
                height={200}
                placeholder={'pm.environment.set("requestId", pm.variables.get("$guid"))'}
                onChange={(pre) => patch({ scripts: { ...request.scripts, pre } })}
              />
            </div>
            <div className="script-block">
              <header>
                <h4>Post-response</h4>
                <p>Runs after the response arrives. Postman `pm.*` scripts work unchanged.</p>
              </header>
              <CodeEditor
                value={request.scripts.post ?? ''}
                language="javascript"
                height={200}
                placeholder={'pm.test("status is 200", () => pm.response.to.have.status(200))'}
                onChange={(post) => patch({ scripts: { ...request.scripts, post } })}
              />
            </div>
          </div>
        )}

        {tab === 'tests' && (
          <div className="asserts">
            <p className="hint">
              One expression per line. Each is evaluated against the response; a truthy result
              passes. <code>res.code</code>, <code>res.json()</code>, <code>res.text()</code> and{' '}
              <code>res.headers.get(name)</code> are available.
            </p>
            <CodeEditor
              value={request.asserts.join('\n')}
              language="javascript"
              height={220}
              placeholder={'res.code === 200\nres.json().items.length > 0'}
              onChange={(text) =>
                patch({ asserts: text.split('\n').map((line) => line.trim()).filter(Boolean) })
              }
            />
          </div>
        )}

        {tab === 'docs' && (
          <CodeEditor
            value={request.docs ?? ''}
            placeholder="What this request is for, and anything a teammate needs to know."
            onChange={(docs) => patch({ docs })}
          />
        )}
      </div>
    </div>
  )
}

function BodyTab({ body, onChange }: { body: Body; onChange: (body: Body) => void }): JSX.Element {
  const isFields = body.type === 'form' || body.type === 'urlencoded'
  const language = body.type === 'json' ? 'json' : body.type === 'xml' ? 'xml' : 'text'

  return (
    <div className="body-tab">
      <div className="body-toolbar">
        <select
          className="select"
          value={body.type}
          onChange={(e) => onChange({ ...body, type: e.target.value as BodyType })}
        >
          {BODY_TYPES.map((option) => (
            <option key={option.value} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>

        {body.type === 'json' && (
          <button
            className="ghost-button"
            title="Reformat the JSON body"
            onClick={() => {
              try {
                onChange({ ...body, text: JSON.stringify(JSON.parse(body.text ?? ''), null, 2) })
              } catch {
                // Mid-edit JSON is usually invalid; leaving it alone is the
                // least surprising response to a click on a broken document.
              }
            }}
          >
            Format
          </button>
        )}
      </div>

      {body.type === 'none' && <p className="hint">This request sends no body.</p>}

      {isFields && (
        <KeyValueEditor
          rows={body.fields ?? []}
          onChange={(fields) => onChange({ ...body, fields })}
          nameLabel="Field"
        />
      )}

      {!isFields && body.type !== 'none' && (
        <CodeEditor
          value={body.text ?? ''}
          language={language}
          onChange={(text) => onChange({ ...body, text })}
          placeholder={body.type === 'json' ? '{\n  "key": "value"\n}' : 'Request body'}
        />
      )}
    </div>
  )
}

function AuthTab({ auth, onChange }: { auth: Auth; onChange: (auth: Auth) => void }): JSX.Element {
  return (
    <div className="auth-tab">
      <label className="field">
        <span>Type</span>
        <select
          className="select"
          value={auth.type}
          onChange={(e) => onChange({ ...auth, type: e.target.value as AuthType })}
        >
          {AUTH_TYPES.map((option) => (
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
              spellCheck={false}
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
              spellCheck={false}
              placeholder="X-API-Key"
              onChange={(e) => onChange({ ...auth, key: e.target.value })}
            />
          </label>
          <label className="field">
            <span>Value</span>
            <input
              className="text-input"
              value={auth.value ?? ''}
              spellCheck={false}
              placeholder="{{apiKey}}"
              onChange={(e) => onChange({ ...auth, value: e.target.value })}
            />
          </label>
          <label className="field">
            <span>Send in</span>
            <select
              className="select"
              value={auth.placement ?? 'header'}
              onChange={(e) =>
                onChange({ ...auth, placement: e.target.value as 'header' | 'query' })
              }
            >
              <option value="header">Header</option>
              <option value="query">Query string</option>
            </select>
          </label>
        </>
      )}

      {auth.type === 'inherit' && (
        <p className="hint">Uses whatever the collection defines. Set that under Collection.</p>
      )}
    </div>
  )
}
