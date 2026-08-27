/** The grid used for params, headers, form fields, and environment values. */
import type { KeyValue } from '@shared/types.js'

interface Props {
  rows: KeyValue[]
  onChange: (rows: KeyValue[]) => void
  nameLabel?: string
  valueLabel?: string
  /** Adds a per-row toggle marking the value as a secret. */
  allowSecret?: boolean
  /** Renders values as password fields unless revealed. */
  maskSecrets?: boolean
}

export default function KeyValueEditor({
  rows,
  onChange,
  nameLabel = 'Name',
  valueLabel = 'Value',
  allowSecret = false,
  maskSecrets = false
}: Props): JSX.Element {
  const update = (index: number, patch: Partial<KeyValue>): void => {
    onChange(rows.map((row, i) => (i === index ? { ...row, ...patch } : row)))
  }

  const remove = (index: number): void => {
    onChange(rows.filter((_, i) => i !== index))
  }

  const add = (): void => {
    onChange([...rows, { name: '', value: '', enabled: true }])
  }

  return (
    <div className="kv">
      <div className="kv-head">
        <span />
        <span>{nameLabel}</span>
        <span>{valueLabel}</span>
        <span />
      </div>

      {rows.length === 0 && <p className="kv-empty">Nothing here yet.</p>}

      {rows.map((row, index) => (
        <div className="kv-row" key={index}>
          <input
            type="checkbox"
            checked={row.enabled}
            onChange={(e) => update(index, { enabled: e.target.checked })}
            title={row.enabled ? 'Enabled — click to skip this row' : 'Disabled'}
            aria-label={`Enable ${row.name || 'row'}`}
          />
          <input
            className="kv-input"
            value={row.name}
            placeholder={nameLabel}
            spellCheck={false}
            onChange={(e) => update(index, { name: e.target.value })}
          />
          <input
            className="kv-input"
            type={maskSecrets && row.secret ? 'password' : 'text'}
            value={row.value}
            placeholder={valueLabel}
            spellCheck={false}
            onChange={(e) => update(index, { value: e.target.value })}
          />
          <span className="kv-actions">
            {allowSecret && (
              <button
                type="button"
                className={`icon-button ${row.secret ? 'on' : ''}`}
                title={row.secret ? 'Secret: kept out of committed files' : 'Mark as secret'}
                onClick={() => update(index, { secret: !row.secret })}
              >
                {row.secret ? '●' : '○'}
              </button>
            )}
            <button
              type="button"
              className="icon-button"
              title="Remove row"
              onClick={() => remove(index)}
            >
              ×
            </button>
          </span>
        </div>
      ))}

      <button type="button" className="ghost-button" onClick={add}>
        + Add row
      </button>
    </div>
  )
}
