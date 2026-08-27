/**
 * The icon set.
 *
 * Inline SVG on a 24×24 grid with a 2px stroke, drawn here rather than pulled
 * from a font or a package: an icon font falls back to whatever the system has
 * (which is how the theme button once rendered a stray arrow), and a package
 * would be a dependency for a few hundred bytes of path data.
 */

export type IconName =
  | 'send'
  | 'plus'
  | 'folder'
  | 'folder-plus'
  | 'file'
  | 'trash'
  | 'play'
  | 'search'
  | 'settings'
  | 'refresh'
  | 'globe'
  | 'chevron-right'
  | 'chevron-down'
  | 'chevron-up-down'
  | 'x'
  | 'sun'
  | 'moon'
  | 'monitor'
  | 'import'
  | 'export'
  | 'panel-right'
  | 'panel-bottom'
  | 'command'
  | 'check'
  | 'alert'
  | 'box'
  | 'layers'
  | 'more'
  | 'copy'
  | 'edit'
  | 'code'
  | 'key'
  | 'list'
  | 'terminal'
  | 'flask'
  | 'book'
  | 'stop'

const PATHS: Record<IconName, string> = {
  send: 'M21 3 10.5 13.5M21 3l-6.5 18-4-8-8-4L21 3Z',
  plus: 'M12 5v14M5 12h14',
  folder: 'M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2.5h7A1.5 1.5 0 0 1 19 10v7.5a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 3 17.5v-10Z',
  'folder-plus':
    'M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2.5h7A1.5 1.5 0 0 1 19 10v7.5a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 3 17.5v-10ZM11 13.5h4M13 11.5v4',
  file: 'M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8l-5-5ZM14 3v5h5',
  trash: 'M4 7h16M10 7V5a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v2M6 7v12a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2V7M10 11v6M14 11v6',
  play: 'M7 4.5v15l12-7.5-12-7.5Z',
  stop: 'M6.5 6.5h11v11h-11z',
  search: 'M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14ZM20 20l-4.1-4.1',
  settings:
    'M12 15.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7ZM19.4 15a1.6 1.6 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.6 1.6 0 0 0-1.8-.3 1.6 1.6 0 0 0-1 1.5v.2a2 2 0 1 1-4 0v-.1a1.6 1.6 0 0 0-1-1.5 1.6 1.6 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.6 1.6 0 0 0 .3-1.8 1.6 1.6 0 0 0-1.5-1h-.2a2 2 0 1 1 0-4h.1a1.6 1.6 0 0 0 1.5-1 1.6 1.6 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.6 1.6 0 0 0 1.8.3h.1a1.6 1.6 0 0 0 1-1.5v-.2a2 2 0 1 1 4 0v.1a1.6 1.6 0 0 0 1 1.5 1.6 1.6 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.6 1.6 0 0 0-.3 1.8v.1a1.6 1.6 0 0 0 1.5 1h.2a2 2 0 1 1 0 4h-.1a1.6 1.6 0 0 0-1.5 1Z',
  refresh: 'M20 11a8 8 0 1 0-.6 4M20 5v6h-6',
  globe: 'M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM3.5 9h17M3.5 15h17M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18Z',
  'chevron-right': 'm9.5 5.5 6.5 6.5-6.5 6.5',
  'chevron-down': 'm5.5 9.5 6.5 6.5 6.5-6.5',
  'chevron-up-down': 'm8 10 4-4 4 4M8 14l4 4 4-4',
  x: 'M6 6l12 12M18 6 6 18',
  sun: 'M12 16.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9ZM12 2v2M12 20v2M4.2 4.2l1.5 1.5M18.3 18.3l1.5 1.5M2 12h2M20 12h2M4.2 19.8l1.5-1.5M18.3 5.7l1.5-1.5',
  moon: 'M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5Z',
  monitor: 'M4 5h16v11H4zM9 20h6M12 16v4',
  import: 'M12 3v11M7.5 10 12 14.5 16.5 10M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2',
  export: 'M12 14.5v-11M7.5 8 12 3.5 16.5 8M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2',
  'panel-right': 'M4 5h16v14H4zM14 5v14',
  'panel-bottom': 'M4 5h16v14H4zM4 14h16',
  command: 'M9 6.5A2.5 2.5 0 1 0 6.5 9H9V6.5ZM15 6.5A2.5 2.5 0 1 1 17.5 9H15V6.5ZM9 17.5A2.5 2.5 0 1 1 6.5 15H9v2.5ZM15 17.5a2.5 2.5 0 1 0 2.5-2.5H15v2.5ZM9 9h6v6H9z',
  check: 'm5 12.5 4.5 4.5L19 7.5',
  alert: 'M12 4 2.5 20h19L12 4ZM12 10v4M12 17.2v.1',
  box: 'M12 2.5 21 7v10l-9 4.5L3 17V7l9-4.5ZM3 7l9 4.5M21 7l-9 4.5M12 21.5V11.5',
  layers: 'M12 3 3 7.5l9 4.5 9-4.5L12 3ZM3 12.5 12 17l9-4.5M3 17.5 12 22l9-4.5',
  more: 'M12 6.5v.1M12 12v.1M12 17.5v.1',
  copy: 'M9 9h9a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1ZM5 15H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1v1',
  edit: 'M4 20h4L19 9a2.1 2.1 0 0 0-3-3L5 17v3ZM14.5 6.5l3 3',
  code: 'm8 8-4.5 4L8 16M16 8l4.5 4L16 16M13.5 5l-3 14',
  key: 'M14.5 3a6.5 6.5 0 1 0-4.2 11.5L9 16H7v2H5v2H2.5v-3l7-7A6.5 6.5 0 0 1 14.5 3ZM16 8.5v.1',
  list: 'M8 6.5h12M8 12h12M8 17.5h12M4 6.5v.1M4 12v.1M4 17.5v.1',
  terminal: 'm5 7 4.5 4.5L5 16M12.5 17h6.5',
  flask: 'M10 3v6L4.5 18a2 2 0 0 0 1.7 3h11.6a2 2 0 0 0 1.7-3L14 9V3M9 3h6M7.5 14h9',
  book: 'M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5v-15ZM5 19.5A1.5 1.5 0 0 0 6.5 21H19v-3'
}

/** Icons drawn as solid shapes rather than strokes. */
const FILLED = new Set<IconName>(['play', 'stop', 'more'])

interface Props {
  name: IconName
  size?: number
  className?: string
}

export default function Icon({ name, size = 15, className }: Props): JSX.Element {
  const filled = FILLED.has(name)

  return (
    <svg
      className={className ? `icon ${className}` : 'icon'}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path
        d={PATHS[name]}
        {...(filled ? { fill: 'currentColor', strokeWidth: name === 'more' ? 2.4 : 1.8 } : {})}
      />
    </svg>
  )
}
