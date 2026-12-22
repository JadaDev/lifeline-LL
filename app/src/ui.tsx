import { Copy, Dices, Eye, EyeOff, LoaderCircle, X } from "lucide-react";
import { createContext, ReactNode, useCallback, useContext, useEffect, useRef, useState } from "react";

// ---- messages ----

type Toast = { id: number; text: string; bad: boolean };
const ToastContext = createContext<(text: string, bad?: boolean) => void>(() => {});
export const useToast = () => useContext(ToastContext);

export function Toasts({ children }: { children: ReactNode }) {
  const [list, setList] = useState<Toast[]>([]);
  const next = useRef(0);
  const drop = (id: number) => setList((l) => l.filter((t) => t.id !== id));
  const push = useCallback((text: string, bad = false) => {
    const id = ++next.current;
    setList((l) => [...l.slice(-3), { id, text, bad }]);
    setTimeout(() => drop(id), bad ? 9000 : 4000);
  }, []);
  return (
    <ToastContext.Provider value={push}>
      {children}
      <div className="toasts" role="status">
        {list.map((t) => (
          <div key={t.id} className={`toast ${t.bad ? "bad" : ""}`}>
            <span>{t.text}</span>
            <button className="icon" aria-label="Dismiss" onClick={() => drop(t.id)}><X size={14} /></button>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}

// ---- controls ----

export function Button({ busy, kind = "", icon, children, ...p }: {
  busy?: boolean; kind?: "primary" | "danger" | "quiet" | ""; icon?: ReactNode;
} & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" {...p} className={`btn ${kind} ${p.className ?? ""}`} disabled={p.disabled || busy}>
      {busy ? <LoaderCircle size={15} className="spin" /> : icon}
      {children}
    </button>
  );
}

export function Modal({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [closing, setClosing] = useState(false);
  useEffect(() => {
    ref.current?.showModal();
    // Opening moves the focus to the first button, which is the close button.
    ref.current?.querySelector<HTMLElement>("form input, form textarea, footer .btn")?.focus();
  }, []);
  // Let the dialog fade out before React removes it (Esc and the close button).
  const close = () => {
    setClosing(true);
    setTimeout(onClose, 150);
  };
  return (
    <dialog ref={ref} className={closing ? "closing" : ""} aria-label={title} onCancel={(e) => { e.preventDefault(); close(); }}>
      <header><h2>{title}</h2><button className="icon" aria-label="Close" onClick={close}><X size={16} /></button></header>
      {children}
    </dialog>
  );
}

/** Ask before something that is hard to undo. `run` may fail; the dialog then stays open and says why. */
export function Confirm({ title, text, action, onClose, run, danger = true }: {
  title: string; text: ReactNode; action: string; onClose: () => void; run: () => Promise<unknown>; danger?: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const go = async () => {
    setBusy(true);
    setError("");
    try { await run(); onClose(); } catch (e) { setError(String(e)); setBusy(false); }
  };
  return (
    <Modal title={title} onClose={onClose}>
      <div className="body">{text}</div>
      {error && <p className="error">{error}</p>}
      <footer>
        <Button onClick={onClose}>Cancel</Button>
        <Button kind={danger ? "danger" : "primary"} busy={busy} onClick={go}>{action}</Button>
      </footer>
    </Modal>
  );
}

export function Ask({ title, label, initial = "", action, onClose, run }: {
  title: string; label: string; initial?: string; action: string; onClose: () => void; run: (v: string) => Promise<unknown>;
}) {
  const [value, setValue] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try { await run(value.trim()); onClose(); } catch (e) { setError(String(e)); setBusy(false); }
  };
  return (
    <Modal title={title} onClose={onClose}>
      <form onSubmit={submit}>
        <label className="field"><span>{label}</span><input autoFocus value={value} spellCheck={false} onChange={(e) => setValue(e.target.value)} onFocus={(e) => e.target.select()} /></label>
        {error && <p className="error">{error}</p>}
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" busy={busy} disabled={!value.trim()}>{action}</Button></footer>
      </form>
    </Modal>
  );
}

/** 20 characters with every class Windows asks for, and none that look alike. */
export function makePassword() {
  const sets = ["abcdefghjkmnpqrstuvwxyz", "ABCDEFGHJKMNPQRSTUVWXYZ", "23456789", "!#%+=?@_"];
  const all = sets.join("");
  const pick = (s: string) => {
    // Drop values that would make early characters more likely.
    const limit = 256 - (256 % s.length), b = new Uint8Array(1);
    do crypto.getRandomValues(b); while (b[0] >= limit);
    return s[b[0] % s.length];
  };
  for (;;) {
    const p = Array.from({ length: 20 }, () => pick(all)).join("");
    if (sets.every((s) => [...p].some((c) => s.includes(c)))) return p;
  }
}

export function PasswordField({ label, value, onChange, generate, autoFocus }: {
  label: string; value: string; onChange: (v: string) => void; generate?: boolean; autoFocus?: boolean;
}) {
  const [shown, setShown] = useState(false);
  const toast = useToast();
  return (
    <label className="field">
      <span>{label}</span>
      <div className="with-buttons">
        <input type={shown ? "text" : "password"} className={shown ? "mono" : ""} value={value} autoFocus={autoFocus} autoComplete="off" spellCheck={false} onChange={(e) => onChange(e.target.value)} />
        {generate && <button type="button" className="icon" title="Make a strong password" aria-label="Make a strong password" onClick={() => { onChange(makePassword()); setShown(true); }}><Dices size={16} /></button>}
        {generate && value && <button type="button" className="icon" title="Copy" aria-label="Copy password" onClick={() => navigator.clipboard.writeText(value).then(() => toast("Password copied"))}><Copy size={16} /></button>}
        <button type="button" className="icon" title={shown ? "Hide" : "Show"} aria-label={shown ? "Hide password" : "Show password"} onClick={() => setShown(!shown)}>{shown ? <EyeOff size={16} /> : <Eye size={16} />}</button>
      </div>
    </label>
  );
}

export function Loading({ text = "Loading" }: { text?: string }) {
  return <div className="note"><LoaderCircle size={18} className="spin" />{text}</div>;
}

export function Failed({ error, retry }: { error: string; retry: () => void }) {
  return <div className="note"><p>{error}</p><Button onClick={retry}>Try again</Button></div>;
}

/** Load something now, on demand, and every `every` ms while `active`. Old data stays while reloading. */
export function useLoad<T>(load: () => Promise<T>, active: boolean, every = 0) {
  const [data, setData] = useState<T>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const fn = useRef(load);
  fn.current = load;
  const running = useRef<Promise<void> | null>(null);
  const reload = useCallback(() => {
    // One request at a time: a slow machine must not collect a queue of polls.
    running.current ??= (async () => {
      setBusy(true);
      try { setData(await fn.current()); setError(""); } catch (e) { setError(String(e)); }
      setBusy(false);
      running.current = null;
    })();
    return running.current;
  }, []);
  useEffect(() => {
    if (!active) return;
    reload();
    if (!every) return;
    const t = setInterval(reload, every);
    return () => clearInterval(t);
  }, [active, every, reload]);
  return { data, error, busy, reload, setData };
}

// ---- table ----

export type Column<T> = { id: string; title: string; width: string; cell: (row: T) => ReactNode; sort?: (a: T, b: T) => number; right?: boolean };
const ROW = 36;

/** A sortable table that draws only the visible rows, so System32 or 500 processes stay quick. */
export function Table<T>({ rows, columns, rowKey, initialSort, selected, onSelect, onOpen, empty, label, checks }: {
  rows: T[]; columns: Column<T>[]; rowKey: (r: T) => string; initialSort?: string; label: string;
  selected?: Set<string>; onSelect?: (keys: Set<string>) => void; onOpen?: (r: T) => void; empty: string;
  /** Show a box in front of each row, to pick several without the keyboard. */
  checks?: boolean;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(600);
  const [sort, setSort] = useState({ id: initialSort ?? "", down: false });
  const anchor = useRef(0);
  const cursor = useRef(0);
  useEffect(() => {
    const el = box.current!;
    const o = new ResizeObserver(() => setHeight(el.clientHeight));
    o.observe(el);
    return () => o.disconnect();
  }, []);

  const by = columns.find((c) => c.id === sort.id)?.sort;
  const list = by ? [...rows].sort((a, b) => (sort.down ? by(b, a) : by(a, b))) : rows;
  const from = Math.max(0, Math.floor(top / ROW) - 6);
  const shown = list.slice(from, from + Math.ceil(height / ROW) + 12);
  const grid = { gridTemplateColumns: (checks ? "15px " : "") + columns.map((c) => c.width).join(" ") };
  const picked = checks ? list.filter((r) => selected?.has(rowKey(r))).length : 0;

  const pick = (i: number, e: { shiftKey: boolean; ctrlKey: boolean }) => {
    if (!onSelect || !list[i]) return;
    cursor.current = i;
    const key = rowKey(list[i]);
    if (e.shiftKey) {
      const [a, b] = [Math.min(anchor.current, i), Math.max(anchor.current, i)];
      onSelect(new Set(list.slice(a, b + 1).map(rowKey)));
    } else {
      anchor.current = i;
      const next = new Set(e.ctrlKey ? selected : []);
      if (e.ctrlKey && next.has(key)) next.delete(key); else next.add(key);
      onSelect(next);
    }
  };
  const keys = (e: React.KeyboardEvent) => {
    if (e.target !== box.current || !onSelect) return;
    const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 15, PageUp: -15 }[e.key];
    if (step) {
      e.preventDefault();
      const i = Math.max(0, Math.min(list.length - 1, selected?.size ? cursor.current + step : 0));
      pick(i, { shiftKey: e.shiftKey, ctrlKey: false });
      const y = i * ROW, el = box.current!;
      if (y < el.scrollTop) el.scrollTop = y;
      else if (y + ROW * 2 > el.scrollTop + el.clientHeight) el.scrollTop = y + ROW * 2 - el.clientHeight;
    } else if (e.key === "Enter" && list[cursor.current]) onOpen?.(list[cursor.current]);
    else if (e.key === "a" && e.ctrlKey) { e.preventDefault(); onSelect(new Set(list.map(rowKey))); }
  };
  return (
    <div className="table" role="grid" aria-label={label} aria-rowcount={list.length} ref={box} tabIndex={onSelect ? 0 : -1} onKeyDown={keys} onScroll={(e) => setTop(e.currentTarget.scrollTop)}>
      <div className="thead" role="row" style={grid}>
        {checks && <div role="columnheader"><input type="checkbox" aria-label="Select all" disabled={!list.length} checked={!!picked && picked === list.length} ref={(el) => { if (el) el.indeterminate = !!picked && picked < list.length; }}
          onChange={() => onSelect?.(new Set(picked === list.length ? [] : list.map(rowKey)))} /></div>}
        {columns.map((c) => (
          <div key={c.id} role="columnheader" className={c.right ? "right" : ""} aria-sort={sort.id === c.id ? (sort.down ? "descending" : "ascending") : undefined}>
            {c.sort ? <button onClick={() => setSort({ id: c.id, down: sort.id === c.id ? !sort.down : !!c.right })}>{c.title}{sort.id === c.id && (sort.down ? " ↓" : " ↑")}</button> : c.title}
          </div>
        ))}
      </div>
      {!list.length && <div className="note">{empty}</div>}
      <div className="tbody" style={{ height: list.length * ROW }}>
        {shown.map((r, i) => {
          const key = rowKey(r);
          return (
            <div key={key} role="row" aria-selected={selected?.has(key)} className="tr" style={{ ...grid, top: (from + i) * ROW }} onClick={(e) => pick(from + i, e)} onDoubleClick={() => onOpen?.(r)}>
              {checks && <div role="gridcell" className="box" onDoubleClick={(e) => e.stopPropagation()} onClick={(e) => { e.stopPropagation(); pick(from + i, { shiftKey: e.shiftKey, ctrlKey: true }); }}><input type="checkbox" tabIndex={-1} aria-label="Select" checked={!!selected?.has(key)} readOnly /></div>}
              {columns.map((c) => <div key={c.id} role="gridcell" className={c.right ? "right" : ""}>{c.cell(r)}</div>)}
            </div>
          );
        })}
      </div>
    </div>
  );
}

export const byText = <T,>(f: (r: T) => string) => (a: T, b: T) => f(a).localeCompare(f(b), undefined, { numeric: true });
export const byNumber = <T,>(f: (r: T) => number) => (a: T, b: T) => f(a) - f(b);
