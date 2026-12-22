import { defaultKeymap, history, historyKeymap, indentWithTab, isolateHistory } from "@codemirror/commands";
import { bracketMatching, foldGutter, foldKeymap, indentOnInput, indentUnit, syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState } from "@codemirror/state";
import { drawSelection, dropCursor, EditorView, highlightActiveLine, highlightActiveLineGutter, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ArrowLeft, Lock, Save, Search, WrapText } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, Encoding, Entry, TextFile } from "../api";
import { Button, Confirm, useToast } from "../ui";
import { colours, languageOf } from "./languages";

const ENCODINGS: Record<Encoding, string> = { "utf-8": "UTF-8", "utf-8-bom": "UTF-8 with BOM", "utf-16le": "UTF-16", "utf-16be": "UTF-16 BE", "windows-1252": "Windows-1252" };

/** Edits that were never saved, for example because the connection broke. Opening the file again brings them back. */
const drafts = new Map<string, { text: string; encoding: Encoding; stamp: string }>();

const ENDINGS: Record<string, string> = { "\n": "LF", "\r\n": "CRLF", "\r": "CR" };
/** The line ending all lines share, or null when the file mixes them. */
function ending(text: string, windows: boolean) {
  const kinds = new Set(text.match(/\r\n|\r|\n/g));
  return kinds.size > 1 ? null : [...kinds][0] ?? (windows ? "\r\n" : "\n");
}
/** What the Tab key inserts: the same as the first indented line. */
function indent(text: string) {
  const first = text.match(/^(\t| {2,})(?=\S)/m)?.[1];
  return first === "\t" ? "\t" : first === "  " ? "  " : "    ";
}

export default function Editor({ session, machineId, entry, file, windows, onClose, onSaved }: {
  session: string; machineId: string; entry: Entry; file: TextFile; windows: boolean; onClose: () => void; onSaved: () => void;
}) {
  const toast = useToast();
  const box = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>(null);
  const wrapping = useRef(new Compartment());
  const draftKey = `${machineId}|${entry.path}`;
  const [draft] = useState(() => drafts.get(draftKey));
  const [eol] = useState(() => ending(file.text, windows));
  const [encoding, setEncoding] = useState<Encoding>(draft?.encoding ?? file.encoding);
  const [wrap, setWrap] = useState(() => localStorage.getItem("wrap") === "yes");
  const [dirty, setDirty] = useState(!!draft);
  const [saving, setSaving] = useState(false);
  const [at, setAt] = useState({ line: 1, column: 1, selected: 0 });
  const [confirm, setConfirm] = useState<"leave" | "quit" | "changed" | null>(null);
  // Writing through a link would put a plain file in the link's place.
  const locked = entry.link;
  const language = languageOf(entry.path);

  /** With one kind of line ending the text is edited with plain "\n". Mixed ones stay as they are. */
  const contents = () => {
    const s = view.current!.state;
    return eol === null ? s.sliceDoc() : eol === "\n" ? s.doc.toString() : s.doc.toString().replaceAll("\n", eol);
  };
  const saved = useRef({ text: file.text, encoding: file.encoding, stamp: draft?.stamp ?? file.stamp });
  const latest = useRef({ dirty, encoding });
  latest.current = { dirty, encoding };
  const discard = useRef(false);
  const compare = () => setDirty(contents() !== saved.current.text || latest.current.encoding !== saved.current.encoding);

  useEffect(() => {
    const language_ = new Compartment();
    const v = new EditorView({
      parent: box.current!,
      state: EditorState.create({
        doc: draft?.text ?? file.text,
        extensions: [
          eol === null ? EditorState.lineSeparator.of("\n") : [],
          lineNumbers(), highlightActiveLineGutter(), foldGutter(), highlightSpecialChars(), history(), drawSelection(), dropCursor(),
          EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(locked), indentOnInput(), bracketMatching(), highlightActiveLine(), highlightSelectionMatches(), search({ top: true }),
          EditorState.phrases.of({ next: "Next", previous: "Previous", all: "Select all", replace: "Replace", "replace all": "Replace all", "match case": "Match case", regexp: "Pattern", "by word": "Whole words" }),
          syntaxHighlighting(colours), indentUnit.of(indent(file.text)),
          keymap.of([...searchKeymap, ...historyKeymap, ...foldKeymap, ...defaultKeymap, indentWithTab]),
          wrapping.current.of(wrap ? EditorView.lineWrapping : []), language_.of([]),
          // Windows puts "\r\n" on the clipboard, which must not get into a file that is kept as it is.
          EditorView.clipboardInputFilter.of((text) => text.replace(/\r\n?/g, "\n")),
          EditorView.contentAttributes.of({ "aria-label": entry.name, spellcheck: "false" }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) compare();
            if (u.docChanged || u.selectionSet) {
              const { head, from, to } = u.state.selection.main, line = u.state.doc.lineAt(head);
              setAt({ line: line.number, column: head - line.from + 1, selected: to - from });
            }
          }),
        ],
      }),
    });
    view.current = v;
    v.focus();
    if (draft) toast(`Your unsaved changes to ${entry.name} are back`);
    let gone = false;
    language.load().then((l) => { if (!gone) v.dispatch({ effects: language_.reconfigure(l) }); }, () => {});
    return () => {
      gone = true;
      if (latest.current.dirty && !locked && !discard.current) {
        drafts.set(draftKey, { text: contents(), encoding: latest.current.encoding, stamp: saved.current.stamp });
        toast(`${entry.name} was not saved. Your changes are kept until you close LL Controller: open the file again to get them back.`, true);
      } else drafts.delete(draftKey);
      v.destroy();
    };
  }, []);
  useEffect(() => {
    localStorage.setItem("wrap", wrap ? "yes" : "no");
    view.current?.dispatch({ effects: wrapping.current.reconfigure(wrap ? EditorView.lineWrapping : []) });
  }, [wrap]);
  useEffect(() => { if (view.current) compare(); }, [encoding]);
  // A closed dialog leaves the focus nowhere, and the shortcuts would stop working.
  useEffect(() => { if (!confirm) view.current?.focus(); }, [confirm]);
  useEffect(() => {
    if (!dirty || locked) return;
    const un = getCurrentWindow().onCloseRequested((e) => { e.preventDefault(); setConfirm("quit"); });
    return () => { un.then((f) => f()); };
  }, [dirty, locked]);

  const save = async (force = false) => {
    if (saving || locked) return;
    setSaving(true);
    try {
      const text = contents();
      // Undo stops at what was saved.
      view.current!.dispatch({ annotations: isolateHistory.of("full") });
      const stamp = await api.saveText(session, entry.path, text, encoding, force ? null : saved.current.stamp);
      if (stamp === null) { setConfirm("changed"); return; }
      saved.current = { text, encoding, stamp };
      // More may have been typed while this was on its way.
      compare();
      toast(`${entry.name} saved`);
      onSaved();
    } catch (e) {
      if (force) throw e;
      toast(`${entry.name}: ${e}`, true);
    } finally { setSaving(false); }
  };
  const leave = () => { discard.current = true; onClose(); };
  return (
    <div className="page fill editor"
      onKeyDown={(e) => { if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "s") { e.preventDefault(); if (dirty) save(); } }}
      // Cut, copy and paste from the menu, which the rest of the app switches off.
      onContextMenu={(e) => { if ((e.target as HTMLElement).closest(".cm-content")) e.stopPropagation(); }}>
      <div className="toolbar">
        <Button icon={<ArrowLeft size={15} />} onClick={() => (dirty && !locked ? setConfirm("leave") : leave())}>Files</Button>
        <div className="document"><b>{entry.name}</b><small className="mono" title={entry.path}>{entry.path}</small></div>
        {dirty && !locked && <span className="unsaved">Not saved</span>}
        <Button kind="quiet" icon={<Search size={15} />} title="Find and replace (Ctrl+F)" onClick={() => openSearchPanel(view.current!)}>Find</Button>
        <Button kind="quiet" icon={<WrapText size={15} />} aria-pressed={wrap} title="Break long lines to fit the window" onClick={() => setWrap(!wrap)}>Wrap</Button>
        {!locked && <Button kind="primary" icon={<Save size={15} />} title="Save (Ctrl+S)" busy={saving} disabled={!dirty} onClick={() => { view.current!.focus(); save(); }}>Save</Button>}
      </div>
      {locked && <div className="banner plain"><Lock size={15} />This is a link to another file. Open that file to change it.</div>}
      <div className="code" ref={box} />
      <div className="codebar">
        <span>{language.title}</span>
        <span>Line {at.line}, column {at.column}{at.selected ? ` (${at.selected} selected)` : ""}</span>
        <span className="grow" />
        <span title="Line endings">{eol === null ? "Mixed line endings" : ENDINGS[eol]}</span>
        <select aria-label="Encoding" value={encoding} disabled={locked} onChange={(e) => setEncoding(e.target.value as Encoding)}>
          {(Object.keys(ENCODINGS) as Encoding[]).map((e) => <option key={e} value={e}>{ENCODINGS[e]}</option>)}
        </select>
      </div>
      {/* Outside this tab, because the app can be closed while another machine is on screen. */}
      {createPortal(<>
        {(confirm === "leave" || confirm === "quit") && (
          <Confirm title={`Close ${entry.name} without saving?`} text="Your changes to this file are lost." action="Close without saving" onClose={() => setConfirm(null)}
            run={async () => { if (confirm === "quit") await getCurrentWindow().destroy(); else leave(); }} />
        )}
        {confirm === "changed" && (
          <Confirm title={`Replace ${entry.name}?`} text="This file was changed or removed on the machine after you opened it. Saving puts your version in its place." action="Replace" onClose={() => setConfirm(null)} run={() => save(true)} />
        )}
      </>, document.body)}
    </div>
  );
}
