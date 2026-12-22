import { FitAddon } from "@xterm/addon-fit";
import { ITheme, Terminal } from "@xterm/xterm";
import { Plus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, streamChannel } from "../api";
import { Button } from "../ui";
import type { View } from "./Workspace";

const THEMES: Record<string, ITheme> = {
  dark: { background: "#0b1117", foreground: "#dbe4ec", cursor: "#7fb2f5", selectionBackground: "#2c4a6b", black: "#1b2530", brightBlack: "#8fa0b0" },
  light: {
    background: "#ffffff", foreground: "#14202b", cursor: "#1d63c7", selectionBackground: "#c9ddf7", black: "#14202b", red: "#b3261e", green: "#1b7a48", yellow: "#8a5a00", blue: "#1d56ad", magenta: "#8a2f8f", cyan: "#0d6f7c", white: "#5b6a77",
    brightBlack: "#6b7a87", brightRed: "#c9302c", brightGreen: "#1e8a54", brightYellow: "#8f6000", brightBlue: "#1d63c7", brightMagenta: "#9b3aa0", brightCyan: "#0f7d8c", brightWhite: "#14202b",
  },
};

function Term({ session, shell, shown, theme }: { session: string; shell: string; shown: boolean; theme: string }) {
  const box = useRef<HTMLDivElement>(null);
  const term = useRef<Terminal>(null);
  const fit = useRef<FitAddon>(null);
  useEffect(() => {
    const t = new Terminal({ fontFamily: '"IBM Plex Mono", Consolas, monospace', fontSize: 13.5, cursorBlink: true, scrollback: 10000, theme: THEMES[theme] });
    const f = new FitAddon();
    term.current = t;
    fit.current = f;
    t.loadAddon(f);
    t.open(box.current!);
    f.fit();
    let id = "", ended = false, gone = false, early = "";
    // Keystrokes go out in the order they were typed, one call at a time.
    let line = Promise.resolve<unknown>(undefined);
    const send = (data: string) => {
      if (ended) return;
      if (!id) { early += data; return; }
      line = line.then(() => api.shellWrite(id, data)).catch(() => {});
    };
    const end = (text: string) => { if (!ended) { ended = true; t.write(`\r\n\x1b[2m${text}\x1b[0m\r\n`); } };
    t.onData(send);
    t.onResize(({ cols, rows }) => { if (id && !ended) api.shellResize(id, cols, rows).catch(() => {}); });
    t.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown" || !e.ctrlKey || e.altKey) return true;
      if (e.code === "KeyV") return false; // the browser then pastes, which xterm handles
      if (e.code === "KeyC" && t.hasSelection()) {
        navigator.clipboard.writeText(t.getSelection());
        t.clearSelection();
        e.preventDefault();
        return false;
      }
      return true;
    });
    const out = streamChannel((m) => {
      if (m.t === "exit") end("The shell has ended.");
      else if (m.t === "error") end(m.message);
      else if (m.t === "closed") end("The connection was closed.");
    }, (d) => t.write(d));
    api.openShell(session, shell, t.cols, t.rows, out).then((s) => {
      if (gone) { api.closeStream(s); return; }
      id = s;
      api.shellResize(id, t.cols, t.rows).catch(() => {});
      if (early) send(early);
    }, (e) => end(String(e)));
    const o = new ResizeObserver(() => { if (box.current?.offsetWidth) f.fit(); });
    o.observe(box.current!);
    return () => { gone = true; o.disconnect(); if (id) api.closeStream(id); t.dispose(); };
  }, [session, shell]);
  useEffect(() => { if (term.current) term.current.options.theme = THEMES[theme]; }, [theme]);
  useEffect(() => { if (shown) { fit.current?.fit(); term.current?.focus(); } }, [shown]);
  return <div className="term" hidden={!shown} ref={box} />;
}

export default function Terminals({ session, active, windows, privileged, theme }: View & { theme: string }) {
  const next = useRef(1);
  const [tabs, setTabs] = useState(() => [{ id: 0, shell: windows ? "powershell" : "sh" }]);
  const [current, setCurrent] = useState(0);
  const add = (shell: string) => { const id = next.current++; setTabs((t) => [...t, { id, shell }]); setCurrent(id); };
  const close = (id: number) => {
    const rest = tabs.filter((t) => t.id !== id);
    setTabs(rest);
    if (current === id && rest.length) setCurrent(rest[rest.length - 1].id);
  };
  const title = (s: string) => ({ powershell: "PowerShell", cmd: "Command Prompt", sh: "Shell" })[s];
  return (
    <div className="page fill terminals">
      <div className="toolbar">
        <div className="subtabs">
          {tabs.map((t) => <span key={t.id} className={t.id === current ? "on" : ""}><button onClick={() => setCurrent(t.id)}>{title(t.shell)}</button><button className="icon" aria-label={`Close ${title(t.shell)}`} onClick={() => close(t.id)}><X size={13} /></button></span>)}
        </div>
        {(windows ? ["powershell", "cmd"] : ["sh"]).map((s) => <Button key={s} kind="quiet" icon={<Plus size={14} />} onClick={() => add(s)}>{title(s)}</Button>)}
        <span className="grow" />
        <span className="muted">{privileged ? `Runs as ${windows ? "SYSTEM" : "root"}, with full rights` : "Runs with the test receiver's rights"}</span>
      </div>
      {!tabs.length && <div className="note">No terminal is open.</div>}
      {tabs.map((t) => <Term key={t.id} session={session} shell={t.shell} shown={active && t.id === current} theme={theme} />)}
    </div>
  );
}
