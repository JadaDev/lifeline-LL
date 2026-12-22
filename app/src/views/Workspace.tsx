import { Cog, FolderOpen, Gauge, ListTree, LogOut, MonitorPlay, Power, ScrollText, SquareTerminal, Users } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { act, address, Connected, Machine } from "../api";
import { Button, Confirm, useToast } from "../ui";
import Accounts from "./Accounts";
import Files from "./Files";
import Overview from "./Overview";
import Screen from "./Screen";
import { ActivityLog, Processes, Services } from "./Tables";
import Terminals from "./Terminal";
import { Transfers, useTransfers } from "./Transfers";

const TABS = [
  ["overview", "Overview", Gauge], ["screen", "Remote control", MonitorPlay], ["files", "Files", FolderOpen], ["terminal", "Terminal", SquareTerminal],
  ["accounts", "Accounts", Users], ["services", "Services", Cog], ["processes", "Processes", ListTree], ["activity", "Activity", ScrollText],
] as const;
export type Tab = (typeof TABS)[number][0];
export type View = { session: string; active: boolean; windows: boolean; privileged: boolean; machineId: string };

export default function Workspace({ machine, link, visible, full, theme, setFull, onDisconnect }: {
  machine: Machine; link: Connected; visible: boolean; full: boolean; theme: string; setFull: (on: boolean) => void; onDisconnect: () => void;
}) {
  const toast = useToast();
  const windows = link.welcome.platform === "windows";
  const [tab, setTab] = useState<Tab>("overview");
  const [visited, setVisited] = useState<Set<Tab>>(new Set(["overview"]));
  const [power, setPower] = useState(false);
  const [confirm, setConfirm] = useState<"restart" | "shutdown" | null>(null);
  const transfers = useTransfers(link.session);
  const go = useCallback((t: Tab) => { setTab(t); setVisited((v) => new Set(v).add(t)); }, []);
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!power) return;
    const close = (e: MouseEvent) => { if (!menu.current?.contains(e.target as Node)) setPower(false); };
    addEventListener("mousedown", close);
    return () => removeEventListener("mousedown", close);
  }, [power]);

  const view = (t: Tab): View => ({ session: link.session, active: visible && tab === t, windows, privileged: link.welcome.privileged, machineId: link.machine });
  const tabs = TABS.filter(([id]) => windows || id !== "screen");
  return (
    <section className="workspace" hidden={!visible}>
      <header className="head">
        <div className="title"><h1>{machine.name}</h1><p><span className="mono">{address(machine)}</span><span>{link.welcome.os}</span>{!link.welcome.privileged && <span className="warn-text">Test receiver with limited rights</span>}</p></div>
        <div className="menu-anchor" ref={menu}>
          <Button icon={<Power size={15} />} onClick={() => setPower(!power)}>Power</Button>
          {power && <div className="menu" onClick={() => setPower(false)}><button onClick={() => setConfirm("restart")}>Restart</button><button className="bad" onClick={() => setConfirm("shutdown")}>Shut down</button></div>}
        </div>
        <Button icon={<LogOut size={15} />} onClick={onDisconnect}>Disconnect</Button>
      </header>
      <div className="tabs" role="tablist">
        {tabs.map(([id, title, Icon]) => <button key={id} role="tab" aria-selected={tab === id} onClick={() => go(id)}><Icon size={15} />{title}</button>)}
      </div>
      <div className="pane">
        {tabs.filter(([id]) => visited.has(id)).map(([id]) => (
          <div key={id} className="view" role="tabpanel" hidden={tab !== id}>
            {id === "overview" && <Overview {...view(id)} welcome={link.welcome} go={go} />}
            {id === "screen" && <Screen {...view(id)} full={full} setFull={setFull} />}
            {id === "files" && <Files {...view(id)} transfers={transfers} />}
            {id === "terminal" && <Terminals {...view(id)} theme={theme} />}
            {id === "accounts" && <Accounts {...view(id)} />}
            {id === "services" && <Services {...view(id)} />}
            {id === "processes" && <Processes {...view(id)} />}
            {id === "activity" && <ActivityLog {...view(id)} />}
          </div>
        ))}
      </div>
      <Transfers {...transfers} />
      {confirm && (
        <Confirm title={confirm === "restart" ? `Restart ${machine.name}?` : `Shut down ${machine.name}?`} action={confirm === "restart" ? "Restart" : "Shut down"} onClose={() => setConfirm(null)}
          text={confirm === "restart" ? "Unsaved work on the machine is lost. The receiver comes back by itself, before anyone signs in." : "Unsaved work on the machine is lost. LL Controller cannot turn it on again: you need your provider's panel or someone at the machine."}
          run={async () => { await act(link.session, { op: "power", action: confirm }); toast(confirm === "restart" ? `${machine.name} is restarting` : `${machine.name} is shutting down`); }} />
      )}
    </section>
  );
}
