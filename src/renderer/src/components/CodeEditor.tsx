/** CodeMirror wrapped as a controlled React input. */
import { useEffect, useRef } from 'react'
import { EditorState, type Extension } from '@codemirror/state'
import { EditorView, keymap, lineNumbers, placeholder as placeholderExt } from '@codemirror/view'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { json } from '@codemirror/lang-json'
import { javascript } from '@codemirror/lang-javascript'
import { xml } from '@codemirror/lang-xml'
import { HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { tags as t } from '@lezer/highlight'

export type Language = 'json' | 'javascript' | 'xml' | 'text'

interface Props {
  value: string
  onChange?: (value: string) => void
  language?: Language
  readOnly?: boolean
  placeholder?: string
  /** Fixed height in px; omit to fill the parent. */
  height?: number
  /**
   * Soft-wrap long lines. Turn this off for documents with very long lines:
   * wrapping forces the editor to measure the whole line to work out its
   * height, which is what makes a minified 90 KB payload lock up the UI.
   */
  wrap?: boolean
}

function languageExtension(language: Language): Extension[] {
  switch (language) {
    case 'json':
      return [json()]
    case 'javascript':
      return [javascript()]
    case 'xml':
      return [xml()]
    default:
      return []
  }
}

const theme = EditorView.theme({
  '&': {
    fontSize: '12.5px',
    height: '100%',
    backgroundColor: 'transparent',
    color: 'var(--text)'
  },
  '.cm-scroller': {
    fontFamily: 'var(--mono)',
    lineHeight: '1.65',
    overflow: 'auto',
    padding: '6px 0'
  },
  '.cm-content': { caretColor: 'var(--accent)', padding: '0' },
  '.cm-gutters': {
    backgroundColor: 'transparent',
    border: 'none',
    color: 'var(--text-faint)',
    paddingRight: '6px',
    userSelect: 'none'
  },
  '.cm-lineNumbers .cm-gutterElement': { padding: '0 4px 0 10px', minWidth: '30px' },
  '.cm-activeLine': { backgroundColor: 'var(--bg-hover)' },
  '.cm-activeLineGutter': { backgroundColor: 'transparent', color: 'var(--text-dim)' },
  '&.cm-focused': { outline: 'none' },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: 'var(--accent)' },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection': {
    backgroundColor: 'var(--selection)'
  },
  '.cm-placeholder': { color: 'var(--text-faint)' },
  '.cm-line': { padding: '0 14px' }
})

/**
 * Token colours drawn from the same palette as the rest of the UI, so code
 * reads consistently in both themes without a second set of hard-coded hexes.
 */
const highlight = HighlightStyle.define([
  { tag: [t.keyword, t.moduleKeyword], color: 'var(--violet)' },
  { tag: [t.controlKeyword, t.operatorKeyword], color: 'var(--violet)' },
  { tag: [t.string, t.special(t.string)], color: 'var(--green)' },
  { tag: [t.number, t.bool, t.null], color: 'var(--amber)' },
  { tag: [t.propertyName, t.attributeName], color: 'var(--blue)' },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: 'var(--blue)' },
  { tag: [t.comment, t.lineComment, t.blockComment], color: 'var(--text-faint)', fontStyle: 'italic' },
  { tag: [t.tagName], color: 'var(--rose)' },
  { tag: [t.operator, t.punctuation, t.separator, t.bracket], color: 'var(--text-dim)' },
  { tag: [t.className, t.typeName], color: 'var(--amber)' },
  { tag: [t.definition(t.variableName), t.variableName], color: 'var(--text)' },
  { tag: t.invalid, color: 'var(--rose)' }
])

export default function CodeEditor({
  value,
  onChange,
  language = 'text',
  readOnly = false,
  placeholder,
  height,
  wrap = true
}: Props): JSX.Element {
  const host = useRef<HTMLDivElement>(null)
  const view = useRef<EditorView>()
  // Kept in a ref so the editor is rebuilt only when the language changes,
  // never on every keystroke.
  const onChangeRef = useRef(onChange)
  onChangeRef.current = onChange

  useEffect(() => {
    if (!host.current) return

    const state = EditorState.create({
      doc: value,
      extensions: [
        lineNumbers(),
        history(),
        keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
        ...(wrap ? [EditorView.lineWrapping] : []),
        theme,
        syntaxHighlighting(highlight),
        ...languageExtension(language),
        ...(placeholder ? [placeholderExt(placeholder)] : []),
        EditorState.readOnly.of(readOnly),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) onChangeRef.current?.(update.state.doc.toString())
        })
      ]
    })

    const editor = new EditorView({ state, parent: host.current })
    view.current = editor
    return () => {
      editor.destroy()
      view.current = undefined
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [language, readOnly, placeholder, wrap])

  // Push external changes in without clobbering the cursor while typing.
  useEffect(() => {
    const editor = view.current
    if (!editor) return
    const current = editor.state.doc.toString()
    if (current === value) return
    editor.dispatch({ changes: { from: 0, to: current.length, insert: value } })
  }, [value])

  return (
    <div
      ref={host}
      className="code-editor"
      style={height ? { height: `${height}px` } : undefined}
    />
  )
}
