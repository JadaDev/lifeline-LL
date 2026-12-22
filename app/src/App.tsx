import { getCurrentWindow } from "@tauri-apps/api/window";
import { Minus, Monitor, Moon, MoreHorizontal, Plus, Server, Square, Sun, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { address, api, Connected, Machine } from "./api";
import { Ask, Confirm, useToast } from "./ui";
import Connect from "./views/Connect";
import Workspace from "./views/Workspace";

type Theme = "light" | "dark";
const win = getCurrentWindow();

export function Mark({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path d="M2 12h4.5l2.4-6 4 12 2.4-6H22" />
    </svg>
  );
}

export default function App() {
  const toast = useToast();
  const [machines, setMachines] = useState<Machine[]>([]);
  const [open, setOpen] = useState<Record<string, Connected>>({});
  const [current, setCurrent] = useState<string | null>(null);
  const [connecting, setConnecting] = useState<string | null>(null);
  const [answers, setAnswers] = useState<Record<string, number | null>>({});
  const [menu, setMenu] = useState<string | null>(null);
  const [dialog, setDialog] = useState<{ kind: "rename" | "remove"; machine: Machine } | null>(null);
  const [full, setFull] = useState(false);
  const [theme, setTheme] = useState<Theme>(() => (localStorage.getItem("theme") as Theme) ?? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"));

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("theme", theme);
  }, [theme]);

  const refresh = useCallback(() => api.machines().then(setMachines), []);
  useEffect(() => { refresh(); }, [refresh]);

  useEffect(() => {
    const check = () => machines.forEach((m) => api.probe(m.host, m.port).then((ms) => setAnswers((a) => ({ ...a, [m.id]: ms })), () => setAnswers((a) => ({ ...a, [m.id]: null }))));
    check();
    const t = setInterval(check, 30000);
    return () => clearInterval(t);
  }, [machines]);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    addEventListener("click", close);
    return () => removeEventListener("click", close);
  }, [menu]);

  const connected = (c: Connected) => {
    setOpen((o) => ({ ...o, [c.machine]: c }));
    setCurrent(c.machine);
    refresh();
  };
  const choose = async (m: Machine) => {
    setCurrent(m.id);
    if (open[m.id] || !m.remembered || connecting) return;
    setConnecting(m.id);
    try { connected(await api.connectSaved(m.id)); } catch (e) { toast(String(e), true); }
    setConnecting(null);
  };
  const disconnect = (id: string) => {
    if (open[id]) api.disconnect(open[id].session);
    setOpen(({ [id]: _, ...rest }) => rest);
  };
  const fullscreen = async (on: boolean) => { await win.setFullscreen(on); setFull(on); };

  const machine = machines.find((m) => m.id === current);
  return (
    <div className={`app ${full ? "full" : ""}`}>
      <div className="titlebar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region><Mark />LL Controller</div>
        <div className="window">
          <button aria-label="Minimize" onClick={() => win.minimize()}><Minus size={15} /></button>
          <button aria-label="Maximize" onClick={() => win.toggleMaximize()}><Square size={12} /></button>
          <button aria-label="Close" className="close" onClick={() => win.close()}><X size={16} /></button>
        </div>
      </div>
      <nav className="rail" aria-label="Machines">
        <button className={`add ${current ? "" : "on"}`} onClick={() => setCurrent(null)}><Plus size={16} />Connect to a machine</button>
        <div className="list">
          {machines.map((m) => {
            const state = open[m.id] ? "open" : connecting === m.id ? "wait" : m.id in answers ? (answers[m.id] === null ? "down" : "up") : "unknown";
            const says = { open: "Connected", wait: "Connecting", down: "No answer", up: "Answers", unknown: "Checking" }[state];
            return (
              <div key={m.id} className={`machine ${current === m.id ? "on" : ""}`}>
                <button className="main" onClick={() => choose(m)}>
                  {m.platform === "linux" ? <Server size={17} /> : <Monitor size={17} />}
                  <span className="who"><b>{m.name}</b><small className="mono">{address(m)}</small></span>
                  <i className={`dot ${state}`} title={says} aria-label={says} />
                </button>
                <button className="icon more" aria-label={`Options for ${m.name}`} onClick={(e) => { e.stopPropagation(); setMenu(menu === m.id ? null : m.id); }}><MoreHorizontal size={16} /></button>
                {menu === m.id && (
                  <div className="menu">
                    {open[m.id] && <button onClick={() => disconnect(m.id)}>Disconnect</button>}
                    <button onClick={() => setDialog({ kind: "rename", machine: m })}>Rename</button>
                    <button className="bad" onClick={() => setDialog({ kind: "remove", machine: m })}>Remove from list</button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
        <button className="theme" onClick={() => setTheme(theme === "dark" ? "light" : "dark")}>{theme === "dark" ? <Sun size={15} /> : <Moon size={15} />}{theme === "dark" ? "Light theme" : "Dark theme"}</button>
        <p className="credit">Made by <b>JadaDev</b><span>JADOVEX</span></p>
      </nav>
      <main>
        {(!machine || !open[machine.id]) && <Connect key={machine?.id ?? "new"} machine={machine} busy={!!machine && connecting === machine.id} onConnected={connected} />}
        {Object.values(open).map((c) => {
          const m = machines.find((m) => m.id === c.machine);
          return m && <Workspace key={c.session} machine={m} link={c} visible={current === c.machine} full={full} theme={theme} setFull={fullscreen} onDisconnect={() => disconnect(m.id)} />;
        })}
      </main>
      {dialog?.kind === "rename" && <Ask title="Rename machine" label="Name" initial={dialog.machine.name} action="Rename" onClose={() => setDialog(null)} run={async (v) => { await api.rename(dialog.machine.id, v); await refresh(); }} />}
      {dialog?.kind === "remove" && (
        <Confirm title={`Remove ${dialog.machine.name}?`} text="This removes it from your list, with its remembered password. The receiver on the machine keeps running, so you can add it again." action="Remove" onClose={() => setDialog(null)}
          run={async () => { disconnect(dialog.machine.id); await api.remove(dialog.machine.id); if (current === dialog.machine.id) setCurrent(null); await refresh(); }} />
      )}
    </div>
  );
}
