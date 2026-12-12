// The code editor of the demo page: CodeMirror, set up for Rust.
//
// This is the one part of the page that needs a build step: `npm run build` bundles it with
// its dependencies into `web/editor.bundle.js`.

import { indentWithTab } from "@codemirror/commands";
import { rust } from "@codemirror/lang-rust";
import { HighlightStyle, indentUnit, syntaxHighlighting } from "@codemirror/language";
import { EditorState, Prec } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { basicSetup } from "codemirror";

// All colors are the page's CSS variables, so the editor follows its light and dark modes.
const theme = EditorView.theme({
  "&": {
    height: "100%",
    backgroundColor: "var(--panel)",
    color: "var(--text)",
    fontSize: "13px",
  },
  "&.cm-focused": {
    outline: "none",
  },
  ".cm-scroller": {
    fontFamily: "var(--mono)",
    lineHeight: "1.5",
  },
  ".cm-content": {
    padding: "12px 0",
    caretColor: "var(--text)",
  },
  ".cm-cursor, .cm-dropCursor": {
    borderLeftColor: "var(--text)",
  },
  ".cm-gutters": {
    backgroundColor: "var(--panel)",
    color: "var(--muted)",
    border: "none",
  },
  ".cm-lineNumbers .cm-gutterElement": {
    padding: "0 8px 0 16px",
  },
  ".cm-activeLine, .cm-activeLineGutter": {
    backgroundColor: "var(--editor-active-line)",
  },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection":
    {
      backgroundColor: "var(--editor-selection)",
    },
  ".cm-selectionMatch": {
    backgroundColor: "var(--editor-match)",
  },
  "&.cm-focused .cm-matchingBracket": {
    backgroundColor: "var(--editor-match)",
    outline: "1px solid var(--border)",
  },
  ".cm-foldPlaceholder": {
    backgroundColor: "transparent",
    border: "1px solid var(--border)",
    color: "var(--muted)",
  },
  ".cm-panels": {
    backgroundColor: "var(--bg)",
    color: "var(--text)",
  },
  ".cm-panels.cm-panels-bottom": {
    borderTop: "1px solid var(--border)",
  },
  ".cm-textfield, .cm-button": {
    backgroundColor: "var(--panel)",
    backgroundImage: "none",
    border: "1px solid var(--border)",
    color: "var(--text)",
  },
  ".cm-tooltip": {
    backgroundColor: "var(--panel)",
    border: "1px solid var(--border)",
    color: "var(--text)",
  },
  ".cm-tooltip-autocomplete ul li[aria-selected]": {
    backgroundColor: "var(--accent)",
    color: "var(--accent-text)",
  },
});

const highlightStyle = HighlightStyle.define([
  { tag: [tags.keyword, tags.modifier, tags.self, tags.bool], color: "var(--syntax-keyword)" },
  { tag: tags.comment, color: "var(--syntax-comment)", fontStyle: "italic" },
  // Attributes.
  { tag: tags.meta, color: "var(--syntax-comment)" },
  { tag: [tags.string, tags.character, tags.escape], color: "var(--syntax-string)" },
  { tag: [tags.number], color: "var(--syntax-number)" },
  { tag: [tags.typeName, tags.namespace], color: "var(--syntax-type)" },
  {
    tag: [
      tags.function(tags.variableName),
      tags.function(tags.definition(tags.variableName)),
      tags.function(tags.propertyName),
      tags.macroName,
    ],
    color: "var(--syntax-function)",
  },
  // Lifetimes and loop labels.
  { tag: [tags.special(tags.variableName), tags.labelName], color: "var(--syntax-number)" },
  { tag: tags.invalid, color: "var(--error)" },
]);

/**
 * Create the editor inside `parent`.
 *
 * @param {HTMLElement} parent
 * @param {{ label: string, onRun: () => void }} options `label` names the editor for assistive
 *   technology; `onRun` is called on Ctrl+Enter / Cmd+Enter
 */
export function createEditor(parent, { label, onRun }) {
  const extensions = [
    // Before the default keymap, where this key inserts a blank line.
    Prec.highest(
      keymap.of([
        {
          key: "Mod-Enter",
          run: () => {
            onRun();
            return true;
          },
        },
      ]),
    ),
    basicSetup,
    // Tab indents rather than leaving the editor. Escape then Tab moves the focus on.
    keymap.of([indentWithTab]),
    indentUnit.of("    "),
    EditorState.tabSize.of(4),
    rust(),
    theme,
    syntaxHighlighting(highlightStyle),
    EditorView.contentAttributes.of({ "aria-label": label }),
  ];
  const view = new EditorView({ parent, state: EditorState.create({ extensions }) });

  return {
    getCode: () => view.state.doc.toString(),
    /** Replace the whole text with a new document: there is nothing to undo back to. */
    setCode: (code) => view.setState(EditorState.create({ doc: code, extensions })),
    focus: () => view.focus(),
  };
}
