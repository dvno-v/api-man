/** Response viewer: body, headers, test results, console, and what was sent. */
import { useMemo, useState } from 'react'
import type { ExecResult } from '@shared/types.js'
import CodeEditor from './CodeEditor.js'
import Icon, { type IconName } from './Icon.js'
import { formatSize, viewBody } from './body-view.js'

type Tab = 'body' | 'headers' | 'tests' | 'console' | 'sent'

const TAB_ICON: Record<Tab, IconName> = {
  body: 'code',
  headers: 'layers',
  tests: 'flask',
  console: 'terminal',
  sent: 'send'
}

interface Props {
  result?: ExecResult
  sending: boolean
}

function statusClass(status: number): string {
  if (status >= 500) return 'status status-5xx'
  if (status >= 400) return 'status status-4xx'
  if (status >= 300) return 'status status-3xx'
  return 'status status-2xx'
}


export default function ResponsePane({ result, sending }: Props): JSX.Element {
  const [tab, setTab] = useState<Tab>('body')
  const [raw, setRaw] = useState(false)

  const response = result?.response
  const contentType = response?.headers['content-type']

  const view = useMemo(
    () => (response && !response.bodyIsBase64 ? viewBody(response.body, contentType, raw) : undefined),
    [response, contentType, raw]
  )

  if (sending) {
    return (
      <div className="response-pane empty">
        <div className="empty-card">
          <span className="spinner" />
          <p>Sending…</p>
        </div>
      </div>
    )
  }

  if (!result) {
    return (
      <div className="response-pane empty">
        <div className="empty-card">
          <Icon name="send" size={20} />
          <p>No response yet</p>
          <span className="empty-detail">
            Hit <kbd>⌘↵</kbd> or press Send.
          </span>
        </div>
      </div>
    )
  }

  const failed = result.tests.filter((t) => !t.passed).length
  const passed = result.tests.length - failed

  return (
    <div className="response-pane">
      <div className="response-head">
        {response ? (
          <>
            <span className={statusClass(response.status)}>
              {response.status} {response.statusText}
            </span>
            <span className="meta">{Math.round(response.timing.totalMs)} ms</span>
            <span className="meta">{formatSize(response.bodySize)}</span>
            {response.redirects.length > 0 && (
              <span className="meta" title={response.redirects.join('\n')}>
                {response.redirects.length} redirect{response.redirects.length === 1 ? '' : 's'}
              </span>
            )}
          </>
        ) : (
          <span className="status status-error">No response</span>
        )}

        {result.tests.length > 0 && (
          <span className={`tests-badge ${failed > 0 ? 'bad' : 'good'}`}>
            {passed}/{result.tests.length} passed
          </span>
        )}
      </div>

      {result.error && (
        <div className="error-strip">
          <Icon name="alert" size={13} />
          {result.error}
        </div>
      )}

      <nav className="tabs">
        {(['body', 'headers', 'tests', 'console', 'sent'] as Tab[]).map((name) => {
          const badge =
            name === 'tests'
              ? result.tests.length
              : name === 'console'
                ? result.console.length
                : name === 'headers'
                  ? Object.keys(response?.headers ?? {}).length
                  : 0
          return (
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
              {badge > 0 && <span className="tab-count">{badge}</span>}
            </button>
          )
        })}
        {tab === 'body' && response && !response.bodyIsBase64 && (
          <label className="raw-toggle">
            <input type="checkbox" checked={raw} onChange={(e) => setRaw(e.target.checked)} />
            Raw
          </label>
        )}
      </nav>

      <div className="tab-body">
        {tab === 'body' &&
          (!response ? (
            <p className="hint">Nothing came back.</p>
          ) : response.bodyIsBase64 ? (
            <p className="hint">
              Binary response ({contentType ?? 'unknown type'}, {formatSize(response.bodySize)}).
              Not shown.
            </p>
          ) : response.body === '' ? (
            <p className="hint">Empty body.</p>
          ) : (
            <div className="body-view">
              {view?.notice && <p className="body-notice">{view.notice}</p>}
              <CodeEditor
                value={view?.text ?? response.body}
                language={view?.language ?? 'text'}
                wrap={view?.wrap ?? true}
                readOnly
              />
            </div>
          ))}

        {tab === 'headers' && (
          <table className="headers-table">
            <tbody>
              {Object.entries(response?.headers ?? {}).map(([name, value]) => (
                <tr key={name}>
                  <td className="header-name">{name}</td>
                  <td className="header-value">{value}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}

        {tab === 'tests' &&
          (result.tests.length === 0 ? (
            <p className="hint">
              No tests ran. Add assertions under the request&apos;s Tests tab, or write a
              post-response script.
            </p>
          ) : (
            <ul className="test-list">
              {result.tests.map((test, index) => (
                <li key={index} className={test.passed ? 'pass' : 'fail'}>
                  <span className="test-mark">{test.passed ? '✓' : '✕'}</span>
                  <span className="test-name">{test.name}</span>
                  {test.error && <span className="test-error">{test.error}</span>}
                </li>
              ))}
            </ul>
          ))}

        {tab === 'console' &&
          (result.console.length === 0 ? (
            <p className="hint">Nothing logged. Use console.log in a script.</p>
          ) : (
            <ul className="console-list">
              {result.console.map((line, index) => (
                <li key={index} className={line.level}>
                  {line.text}
                </li>
              ))}
            </ul>
          ))}

        {tab === 'sent' &&
          (!result.sent ? (
            <p className="hint">The request was never built, so nothing was sent.</p>
          ) : (
            <div className="sent-view">
              <p className="sent-line">
                <strong>{result.sent.method}</strong> {result.sent.url}
              </p>
              <table className="headers-table">
                <tbody>
                  {Object.entries(result.sent.headers).map(([name, value]) => (
                    <tr key={name}>
                      <td className="header-name">{name}</td>
                      <td className="header-value">{value}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {result.sent.body && (
                <CodeEditor value={result.sent.body} readOnly height={220} language="text" />
              )}
            </div>
          ))}
      </div>
    </div>
  )
}
