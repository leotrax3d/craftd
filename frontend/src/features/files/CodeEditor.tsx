/**
 * CodeMirror 6 editor. This module and the language modes are loaded on
 * demand, so the editor costs nothing until a file is opened.
 */
import { useEffect, useRef } from 'react'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { HighlightStyle, StreamLanguage, syntaxHighlighting, type LanguageSupport } from '@codemirror/language'
import { Compartment, EditorState, type Extension } from '@codemirror/state'
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
} from '@codemirror/view'
import { tags } from '@lezer/highlight'
import type { EditorLanguage } from './paths'

async function loadLanguage(lang: EditorLanguage): Promise<Extension> {
  switch (lang) {
    case 'json':
      return ((await import('@codemirror/lang-json')).json() as LanguageSupport)
    case 'properties':
      return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/properties')).properties)
    case 'yaml':
      return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/yaml')).yaml)
    case 'toml':
      return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/toml')).toml)
    case 'plain':
      return []
  }
}

/** Colors readable on both light and dark backgrounds. */
const highlight = HighlightStyle.define([
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: '#8b949e', fontStyle: 'italic' },
  { tag: [tags.string, tags.special(tags.string)], color: '#3fa36b' },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: '#d4883a' },
  { tag: [tags.keyword, tags.definitionKeyword], color: '#a371f7' },
  { tag: [tags.propertyName, tags.definition(tags.propertyName), tags.attributeName], color: '#4a9eed' },
  { tag: [tags.heading, tags.typeName, tags.tagName], color: '#d2a8ff', fontWeight: 'bold' },
  { tag: [tags.meta, tags.punctuation, tags.operator], color: '#8b949e' },
])

const theme = EditorView.theme({
  '&': { height: '100%', fontSize: '13px', color: 'var(--foreground)', backgroundColor: 'transparent' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace' },
  '.cm-content': { caretColor: 'var(--foreground)' },
  '.cm-cursor': { borderLeftColor: 'var(--foreground)' },
  '.cm-gutters': {
    backgroundColor: 'transparent',
    color: 'var(--muted-foreground)',
    borderRight: '1px solid var(--border)',
  },
  '.cm-activeLine, .cm-activeLineGutter': { backgroundColor: 'color-mix(in oklab, var(--muted) 60%, transparent)' },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground': {
    backgroundColor: 'color-mix(in oklab, var(--primary) 30%, transparent)',
  },
})

export default function CodeEditor(props: {
  value: string
  language: EditorLanguage
  label: string
  onChange: (value: string) => void
  onSave: () => void
}) {
  const host = useRef<HTMLDivElement>(null)
  // Callbacks change on every render; the editor reads the latest ones.
  const onChange = useRef(props.onChange)
  const onSave = useRef(props.onSave)
  useEffect(() => {
    onChange.current = props.onChange
    onSave.current = props.onSave
  })

  // Created once per mount; the parent remounts it for another file.
  const initial = useRef(props.value)
  const { language, label } = props
  useEffect(() => {
    if (!host.current) return
    const lang = new Compartment()
    const view = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: initial.current,
        extensions: [
          lineNumbers(),
          highlightActiveLineGutter(),
          highlightSpecialChars(),
          history(),
          drawSelection(),
          highlightActiveLine(),
          syntaxHighlighting(highlight),
          theme,
          lang.of([]),
          keymap.of([
            { key: 'Mod-s', preventDefault: true, run: () => (onSave.current(), true) },
            indentWithTab,
            ...defaultKeymap,
            ...historyKeymap,
          ]),
          EditorView.contentAttributes.of({ 'aria-label': label }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) onChange.current(u.state.doc.toString())
          }),
        ],
      }),
    })
    let alive = true
    void loadLanguage(language).then((ext) => {
      if (alive) view.dispatch({ effects: lang.reconfigure(ext) })
    })
    return () => {
      alive = false
      view.destroy()
    }
  }, [language, label])

  return <div ref={host} className="h-[60vh] min-h-64 overflow-hidden rounded-md border" />
}
