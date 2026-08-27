/**
 * The application bar.
 *
 * Collection and environment are app-wide state, so they belong above both
 * panes rather than buried in the sidebar — the environment in particular
 * changes what every request will do, and needs to be visible at all times.
 */
import { useStore } from '../state/store.js'
import { nextTheme, type Theme } from '../state/theme.js'
import Icon from './Icon.js'

export type SplitDirection = 'columns' | 'rows'

interface Props {
  theme: Theme
  onThemeChange: (theme: Theme) => void
  split: SplitDirection
  onSplitChange: (split: SplitDirection) => void
  onOpenEnvironments: () => void
  onOpenCollection: () => void
  onOpenSettings: () => void
  onOpenPalette: () => void
}

const THEME_ICON: Record<Theme, 'monitor' | 'sun' | 'moon'> = {
  system: 'monitor',
  light: 'sun',
  dark: 'moon'
}

export default function TopBar({
  theme,
  onThemeChange,
  split,
  onSplitChange,
  onOpenEnvironments,
  onOpenCollection,
  onOpenSettings,
  onOpenPalette
}: Props): JSX.Element {
  const collection = useStore((s) => s.collection)
  const workspaces = useStore((s) => s.workspaces)
  const loadWorkspace = useStore((s) => s.loadWorkspace)
  const environments = useStore((s) => s.environments)
  const activeEnv = useStore((s) => s.activeEnv)
  const setEnv = useStore((s) => s.setEnv)

  return (
    <header className="topbar">
      <div className="topbar-brand">
        <span className="brand-mark">
          <Icon name="send" size={13} />
        </span>
        <span className="brand-name">api-man</span>
      </div>

      <div className="topbar-collection">
        {collection ? (
          <>
            <button
              className="chip chip-strong"
              onClick={onOpenCollection}
              title="Collection settings"
            >
              <Icon name="box" size={13} />
              <span className="chip-label">{collection.name}</span>
            </button>

            {workspaces.length > 1 && (
              <div className="chip chip-select" title="Switch collection">
                <Icon name="chevron-up-down" size={12} />
                <select
                  aria-label="Switch collection"
                  value={collection.rootDir}
                  onChange={(e) => void loadWorkspace(e.target.value)}
                >
                  {workspaces.map((workspace) => (
                    <option key={workspace.rootDir} value={workspace.rootDir}>
                      {workspace.name}
                    </option>
                  ))}
                </select>
              </div>
            )}
          </>
        ) : (
          <span className="topbar-empty">No collection open</span>
        )}
      </div>

      <button className="palette-hint" onClick={onOpenPalette} title="Search requests">
        <Icon name="search" size={13} />
        <span>Search</span>
        <kbd>⌘K</kbd>
      </button>

      <div className="topbar-actions">
        {collection && (
          <div className="chip chip-select env-chip" title="Active environment">
            <Icon name="globe" size={13} />
            <select
              aria-label="Active environment"
              className="env-select"
              value={activeEnv}
              onChange={(e) => void setEnv(e.target.value)}
            >
              <option value="">No environment</option>
              {environments.map((env) => (
                <option key={env.filePath} value={env.name}>
                  {env.name}
                </option>
              ))}
            </select>
            <button
              className="icon-button"
              onClick={onOpenEnvironments}
              title="Manage environments"
              aria-label="Manage environments"
            >
              <Icon name="settings" size={13} />
            </button>
          </div>
        )}

        <span className="topbar-divider" />

        <button
          className="icon-button"
          onClick={() => onSplitChange(split === 'columns' ? 'rows' : 'columns')}
          title={split === 'columns' ? 'Switch to stacked layout' : 'Switch to side-by-side layout'}
          aria-label="Toggle layout"
        >
          <Icon name={split === 'columns' ? 'panel-right' : 'panel-bottom'} size={15} />
        </button>

        <button
          className="icon-button"
          onClick={() => onThemeChange(nextTheme(theme))}
          title={`Theme: ${theme}`}
          aria-label={`Theme: ${theme}. Click to change.`}
        >
          <Icon name={THEME_ICON[theme]} size={15} />
        </button>

        <button
          className="icon-button"
          onClick={onOpenSettings}
          title="Settings"
          aria-label="Settings"
        >
          <Icon name="settings" size={15} />
        </button>
      </div>
    </header>
  )
}
