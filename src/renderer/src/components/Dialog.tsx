/**
 * In-app replacements for `window.prompt` and `window.confirm`.
 *
 * Electron does not implement `prompt()` — calling it throws — and `confirm()`
 * blocks the renderer on a native dialog. Both are handled here instead, which
 * also makes them keyboard-driven and testable.
 */
import { useEffect, useRef, useState } from 'react'
import { useStore } from '../state/store.js'

export default function Dialog(): JSX.Element | null {
  const dialog = useStore((s) => s.dialog)
  const closeDialog = useStore((s) => s.closeDialog)

  const [value, setValue] = useState('')
  const input = useRef<HTMLInputElement>(null)

  // Reset and focus whenever a new dialog opens, selecting the default so
  // typing replaces it the way a native prompt does.
  useEffect(() => {
    if (!dialog) return
    setValue(dialog.defaultValue ?? '')
    const id = requestAnimationFrame(() => {
      input.current?.focus()
      input.current?.select()
    })
    return () => cancelAnimationFrame(id)
  }, [dialog])

  useEffect(() => {
    if (!dialog) return
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') {
        e.preventDefault()
        closeDialog(null)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [dialog, closeDialog])

  if (!dialog) return null

  const isText = dialog.kind === 'text'
  const trimmed = value.trim()
  const canConfirm = !isText || trimmed !== ''

  const confirm = (): void => {
    if (!canConfirm) return
    closeDialog(isText ? trimmed : '')
  }

  return (
    <div className="modal-backdrop" onClick={() => closeDialog(null)}>
      <form
        className="dialog"
        role="dialog"
        aria-label={dialog.title}
        onClick={(e) => e.stopPropagation()}
        onSubmit={(e) => {
          e.preventDefault()
          confirm()
        }}
      >
        <h3 className="dialog-title">{dialog.title}</h3>
        {dialog.message && <p className="dialog-message">{dialog.message}</p>}

        {isText && (
          <input
            ref={input}
            className="text-input dialog-input"
            value={value}
            spellCheck={false}
            placeholder={dialog.placeholder ?? ''}
            onChange={(e) => setValue(e.target.value)}
          />
        )}

        <div className="dialog-buttons">
          <button type="button" className="ghost-button" onClick={() => closeDialog(null)}>
            Cancel
          </button>
          <button
            type="submit"
            className={`primary-button ${dialog.danger ? 'danger' : ''}`}
            disabled={!canConfirm}
          >
            {dialog.confirmLabel}
          </button>
        </div>
      </form>
    </div>
  )
}
