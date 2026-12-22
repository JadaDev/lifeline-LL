import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open, save } from "@tauri-apps/plugin-dialog";
import { ArrowUp, CornerDownRight, Download, File, FileArchive, FilePen, Folder, FolderPlus, HardDrive, PencilLine, RefreshCw, Trash2, Upload } from "lucide-react";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { act, api, bytes, Entry, Listing, query, TextFile, when } from "../api";
import { Ask, Button, byNumber, byText, Column, Confirm, Failed, Loading, Table, useToast } from "../ui";
import { Filter } from "./Tables";
import type { TransferQueue } from "./Transfers";
import type { View } from "./Workspace";

// The editor is most of this app's code, so it is loaded when the first file is opened.
const Editor = lazy(() => import("./Editor"));
const EDIT_LIMIT = 5 * 1024 * 1024;
const localName = (p: string) => p.split(/[\\/]/).pop() ?? p;

export default function Files({ session, machineId, active, windows, transfers }: View & { transfers: TransferQueue }) {
  const toast = useToast();
  const [roots, setRoots] = useState<string[]>([]);
  const [here, setHere] = useState<Listing>();
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [filter, setFilter] = useState("");
  const [hidden, setHidden] = useState(true);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [dialog, setDialog] = useState<"mkdir" | "rename" | "delete" | { clash: string[]; all: string[] } | null>(null);
  const [dropping, setDropping] = useState(false);
  const [opening, setOpening] = useState("");
  const [editing, setEditing] = useState<{ entry: Entry; file: TextFile } | null>(null);
  const latest = useRef(0);

  const go = async (path: string) => {
    const turn = ++latest.current;
    setBusy(true);
    try {
      const l = await query(session, "list_dir", { path });
      // A slow answer for a folder the user already left must not win.
      if (turn !== latest.current) return;
      if (l.path !== here?.path) { setFilter(""); setSelected(new Set()); }
      setHere(l);
      setTyped(l.path);
      setError("");
    } catch (e) {
      if (turn !== latest.current) return;
      if (here) { toast(`${path}: ${e}`, true); setTyped(here.path); } else setError(String(e));
    }
    setBusy(false);
  };
  const begin = async () => {
    try {
      const r = await query(session, "roots");
      setRoots(r);
      await go(r.find((x) => x === "C:\\") ?? r[0]);
    } catch (e) { setError(String(e)); }
  };
  useEffect(() => { begin(); }, []);

  const join = (name: string) => {
    const sep = windows ? "\\" : "/";
    return here!.path.endsWith(sep) ? here!.path + name : here!.path + sep + name;
  };
  const upload = async (paths: string[], overwrite: boolean) => {
    const dir = here!.path;
    // One after another, so a big batch does not fight itself for bandwidth.
    for (const from of paths) await transfers.start(localName(from), { kind: "upload", from, path: join(localName(from)), overwrite });
    go(dir);
  };
  const offer = (paths: string[]) => {
    const same = (a: string, b: string) => (windows ? a.toLowerCase() === b.toLowerCase() : a === b);
    const clash = paths.filter((p) => here!.entries.some((e) => same(e.name, localName(p))));
    if (clash.length) setDialog({ clash, all: paths });
    else upload(paths, false);
  };
  const drop = useRef(offer);
  drop.current = offer;
  useEffect(() => {
    if (!active || editing) return;
    const un = getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      setDropping(p.type === "enter" || p.type === "over");
      if (p.type === "drop" && p.paths.length) drop.current(p.paths);
    });
    return () => { un.then((f) => f()); setDropping(false); };
  }, [active, !editing]);

  if (!here) return error ? <Failed error={error} retry={begin} /> : <Loading />;
  const f = filter.toLowerCase();
  const rows = here.entries.filter((e) => (hidden || !e.hidden) && e.name.toLowerCase().includes(f));
  // Only what is on screen: nobody means to delete a file the filter has hidden.
  const chosen = rows.filter((e) => selected.has(e.path));
  const size = chosen.reduce((n, e) => n + e.size, 0);

  const download = async () => {
    const to = await open({ directory: true, title: "Save to", defaultPath: localStorage.getItem("saveTo") ?? undefined });
    if (typeof to !== "string") return;
    localStorage.setItem("saveTo", to);
    for (const e of chosen) await transfers.start(e.name, { kind: "download", path: e.path, dir: e.dir, to });
  };
  const zip = async () => {
    // One item gives the archive its name, several take the name of the folder they are in.
    const name = (chosen.length === 1 ? (chosen[0].dir ? chosen[0].name : chosen[0].name.replace(/(?!^)\.[^.]*$/, "")) : localName(here.path.replace(/[\\/]+$/, "")))
      .replace(/[<>:"/\\|?*]/g, "_").replace(/^_?$/, "files");
    const folder = localStorage.getItem("saveTo");
    const to = await save({ title: "Download as zip", defaultPath: folder ? `${folder}\\${name}.zip` : `${name}.zip`, filters: [{ name: "Zip archive", extensions: ["zip"] }] });
    if (!to) return;
    localStorage.setItem("saveTo", to.replace(/[\\/][^\\/]*$/, ""));
    transfers.start(localName(to), { kind: "zip", items: chosen.map((e) => ({ path: e.path, dir: e.dir, size: e.size })), to });
  };
  const edit = async (e: Entry) => {
    if (opening) return;
    if (e.size > EDIT_LIMIT) { toast(`${e.name} is ${bytes(e.size)}. Files over 5 MB can't be edited here: download it instead.`, true); return; }
    setOpening(e.path);
    try { setEditing({ entry: e, file: await api.readText(session, e.path) }); } catch (x) { toast(`${e.name}: ${x}`, true); }
    setOpening("");
  };
  const pickUpload = async () => {
    const from = await open({ multiple: true, title: "Upload files" });
    if (from?.length) offer(from);
  };
  // Folders first in either direction, as people expect from a file manager.
  const columns: Column<Entry>[] = [
    { id: "name", title: "Name", width: "minmax(0,1fr)", sort: byText((e) => (e.dir ? "0" : "1") + e.name), cell: (e) => <span className={`file ${e.hidden ? "faint" : ""}`}>{e.dir ? <Folder size={16} className="folder" /> : <File size={16} />}<span title={e.name}>{e.name}</span>{e.link && <CornerDownRight size={13} aria-label="Link" />}</span> },
    { id: "modified", title: "Changed", width: "190px", sort: byNumber((e) => e.modified), cell: (e) => when(e.modified) },
    { id: "size", title: "Size", width: "110px", right: true, sort: byNumber((e) => e.size), cell: (e) => (e.dir ? "" : bytes(e.size)) },
  ];
  return (<>
    {editing && (
      <Suspense fallback={<Loading />}>
        <Editor key={editing.entry.path} session={session} machineId={machineId} windows={windows} entry={editing.entry} file={editing.file} onClose={() => setEditing(null)} onSaved={() => go(here.path)} />
      </Suspense>
    )}
    <div className="page fill files" hidden={!!editing}>
      <div className="toolbar">
        <Button icon={<ArrowUp size={15} />} aria-label="Up one folder" title="Up one folder" disabled={!here.parent} onClick={() => go(here.parent!)} />
        <select aria-label="Drive or folder" value={roots.find((r) => here.path.toLowerCase() === r.toLowerCase()) ?? ""} onChange={(e) => e.target.value && go(e.target.value)}>
          <option value="" disabled>{windows ? "Drives" : "Places"}</option>
          {roots.map((r) => <option key={r}>{r}</option>)}
        </select>
        <form className="path" onSubmit={(e) => { e.preventDefault(); go(typed); }}><HardDrive size={15} aria-hidden /><input aria-label="Folder" className="mono" value={typed} spellCheck={false} onChange={(e) => setTyped(e.target.value)} /></form>
        <Filter value={filter} onChange={setFilter} label="Filter this folder" />
        <Button kind="quiet" icon={<RefreshCw size={15} />} aria-label="Refresh" title="Refresh" busy={busy} onClick={() => go(here.path)} />
      </div>
      <div className="toolbar">
        <Button kind="primary" icon={<Download size={15} />} disabled={!chosen.length} onClick={download}>Download{chosen.length > 1 ? ` ${chosen.length} items` : ""}</Button>
        <Button icon={<FileArchive size={15} />} disabled={!chosen.length} title="Pack the selection into one .zip on this computer" onClick={zip}>Download as zip</Button>
        <Button icon={<FilePen size={15} />} disabled={chosen.length !== 1 || chosen[0].dir} busy={!!opening} onClick={() => edit(chosen[0])}>Edit</Button>
        <Button icon={<Upload size={15} />} onClick={pickUpload}>Upload</Button>
        <Button icon={<FolderPlus size={15} />} onClick={() => setDialog("mkdir")}>New folder</Button>
        <Button icon={<PencilLine size={15} />} disabled={chosen.length !== 1} onClick={() => setDialog("rename")}>Rename</Button>
        <Button kind="danger" icon={<Trash2 size={15} />} disabled={!chosen.length} onClick={() => setDialog("delete")}>Delete</Button>
      </div>
      <Table key={here.path} label={`Files in ${here.path}`} rows={rows} columns={columns} rowKey={(e) => e.path} initialSort="name" checks selected={selected} onSelect={setSelected} onOpen={(e) => (e.dir ? go(e.path) : edit(e))} empty={filter ? "Nothing here matches." : "This folder is empty. Drop files here to upload them."} />
      <div className="codebar">
        <span>{rows.length} {rows.length === 1 ? "item" : "items"}</span>
        {chosen.length > 0 && <span>{chosen.length} selected{size ? `, ${bytes(size)}${chosen.some((e) => e.dir) ? " and folders" : ""}` : ""}</span>}
        <span className="grow" />
        <label className="check"><input type="checkbox" checked={hidden} onChange={(e) => setHidden(e.target.checked)} />Hidden files</label>
      </div>
      {dropping && <div className="dropzone"><Upload size={28} />Upload to {here.path}</div>}
      {dialog === "mkdir" && <Ask title="New folder" label="Name" action="Create" onClose={() => setDialog(null)} run={async (v) => { await act(session, { op: "make_dir", path: join(v) }); go(here.path); }} />}
      {dialog === "rename" && <Ask title="Rename" label="New name" initial={chosen[0].name} action="Rename" onClose={() => setDialog(null)} run={async (v) => { await act(session, { op: "rename", from: chosen[0].path, to: join(v) }); setSelected(new Set()); go(here.path); }} />}
      {dialog === "delete" && (
        <Confirm title={chosen.length === 1 ? `Delete ${chosen[0].name}?` : `Delete ${chosen.length} items?`} action="Delete" onClose={() => setDialog(null)}
          text={<>{chosen.some((e) => e.dir) && "Folders are deleted with everything in them. "}This skips the recycle bin and cannot be undone.{chosen.length > 1 && <ul className="names">{chosen.slice(0, 8).map((e) => <li key={e.path}>{e.name}</li>)}{chosen.length > 8 && <li>and {chosen.length - 8} more</li>}</ul>}</>}
          run={async () => {
            const failed: string[] = [];
            for (const e of chosen) await act(session, { op: "delete", path: e.path }).catch((x) => failed.push(`${e.name}: ${x}`));
            setSelected(new Set());
            go(here.path);
            if (failed.length) throw failed.join(" ");
          }} />
      )}
      {dialog && typeof dialog === "object" && (
        <Confirm title={dialog.clash.length === 1 ? `Replace ${localName(dialog.clash[0])}?` : `Replace ${dialog.clash.length} files?`} text="The machine already has files with these names. Their current contents are lost." action="Replace" onClose={() => setDialog(null)} run={async () => { upload(dialog.all, true); }} />
      )}
    </div>
  </>);
}
