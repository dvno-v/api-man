/**
 * Right-click menu for the sidebar tree.
 *
 * Position is nudged back on screen when the menu would overflow, which is the
 * usual failure with a naive `left: clientX` menu near a window edge.
 */
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import Icon, { type IconName } from './Icon.js'

export interface MenuItem {
  label: string
  icon?: IconName
  danger?: boolean
  /** A separator is an item with no label. */
  separator?: boolean
  run?: () => void
}

export interface MenuState {
  x: number
  y: number
  items: MenuItem[]
}

interface Props {
  state: MenuState
  onClose: () => void
}

export default function ContextMenu({ state, onClose }: Props): JSX.Element {
  const menu = useRef<HTMLDivElement>(null)
  const [position, setPosition] = useState({ left: state.x, top: state.y })

  useLayoutEffect(() => {
    const element = menu.current
    if (!element) return

    const { width, height } = element.getBoundingClientRect()
    const margin = 8
    setPosition({
      left: Math.min(state.x, window.innerWidth - width - margin),
      top: Math.min(state.y, window.innerHeight - height - margin)
    })
  }, [state.x, state.y])

  useEffect(() => {
    const close = (): void => onClose()
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') onClose()
    }

    // A click anywhere, a scroll, or Escape dismisses it.
    window.addEventListener('mousedown', close)
    window.addEventListener('resize', close)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('mousedown', close)
      window.removeEventListener('resize', close)
      window.removeEventListener('keydown', onKey)
    }
  }, [onClose])

  return (
    <div
      ref={menu}
      className="context-menu"
      style={position}
      role="menu"
      onMouseDown={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
    >
      {state.items.map((item, index) =>
        item.separator ? (
          <hr key={index} className="context-separator" />
        ) : (
          <button
            key={index}
            role="menuitem"
            className={`context-item ${item.danger ? 'danger' : ''}`}
            onClick={() => {
              onClose()
              item.run?.()
            }}
          >
            {item.icon && <Icon name={item.icon} size={14} />}
            <span>{item.label}</span>
          </button>
        )
      )}
    </div>
  )
}
