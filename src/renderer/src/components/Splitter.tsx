/**
 * A draggable divider between two panes.
 *
 * Sizes are kept per key in localStorage so the layout survives a restart, and
 * the drag is tracked with pointer capture so it keeps working when the cursor
 * runs over the editor or off the window.
 */
import { useCallback, useEffect, useRef, useState } from 'react'

export type Orientation = 'vertical' | 'horizontal'

interface Props {
  orientation: Orientation
  /** Called with the pointer delta in pixels along the resize axis. */
  onDrag: (delta: number) => void
  /** Optional reset, wired to a double-click. */
  onReset?: () => void
  label: string
}

export default function Splitter({ orientation, onDrag, onReset, label }: Props): JSX.Element {
  const last = useRef(0)
  // Whether a drag is active is tracked in a ref, not state: a pointermove can
  // arrive before React has re-rendered, and a stale closure would drop it.
  const active = useRef(false)
  const [dragging, setDragging] = useState(false)

  const vertical = orientation === 'vertical'

  return (
    <div
      className={`splitter splitter-${orientation} ${dragging ? 'dragging' : ''}`}
      role="separator"
      aria-orientation={vertical ? 'vertical' : 'horizontal'}
      aria-label={label}
      onDoubleClick={onReset}
      onPointerDown={(e) => {
        e.preventDefault()
        e.currentTarget.setPointerCapture(e.pointerId)
        last.current = vertical ? e.clientX : e.clientY
        active.current = true
        setDragging(true)
      }}
      onPointerMove={(e) => {
        if (!active.current) return
        const current = vertical ? e.clientX : e.clientY
        onDrag(current - last.current)
        last.current = current
      }}
      onPointerUp={(e) => {
        e.currentTarget.releasePointerCapture(e.pointerId)
        active.current = false
        setDragging(false)
      }}
      onPointerCancel={() => {
        active.current = false
        setDragging(false)
      }}
    >
      <span className="splitter-grip" />
    </div>
  )
}

/** A pixel size persisted under `key`, clamped to [min, max]. */
export function usePaneSize(
  key: string,
  initial: number,
  min: number,
  max: number
): [number, (delta: number) => void, () => void] {
  const [size, setSize] = useState(() => {
    try {
      const stored = Number(localStorage.getItem(key))
      if (Number.isFinite(stored) && stored >= min && stored <= max) return stored
    } catch {
      // Storage can be unavailable; the default is fine.
    }
    return initial
  })

  useEffect(() => {
    try {
      localStorage.setItem(key, String(size))
    } catch {
      // Not being able to remember the layout is not worth an error.
    }
  }, [key, size])

  const resize = useCallback(
    (delta: number) => setSize((current) => Math.min(max, Math.max(min, current + delta))),
    [min, max]
  )

  const reset = useCallback(() => setSize(initial), [initial])

  return [size, resize, reset]
}
