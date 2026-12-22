import { CircleAlert, CircleCheck, Play, RefreshCw, RotateCw, Search, Square } from "lucide-react";
import { useState } from "react";
import { act, AuditEntry, bytes, Process, query, Service, when } from "../api";
import { Button, byNumber, byText, Column, Confirm, Failed, Loading, Table, useLoad, useToast } from "../ui";
import type { View } from "./Workspace";

export function Filter({ value, onChange, label }: { value: string; onChange: (v: string) => void; label: string }) {
  return <div className="search"><Search size={15} aria-hidden /><input type="search" aria-label={label} placeholder={label} value={value} spellCheck={false} onChange={(e) => onChange(e.target.value)} /></div>;
}

const START = { auto: "Automatic", manual: "Manual", disabled: "Disabled", other: "Other" };
const STATE = { running: "Running", stopped: "Stopped", pending: "Changing" };

export function Services({ session, active }: View) {
  const toast = useToast();
  const { data, error, busy, reload } = useLoad(() => query(session, "services"), active);
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [working, setWorking] = useState("");
  const [confirm, setConfirm] = useState<{ s: Service; action: "stop" | "restart" | "disable" } | null>(null);
  if (!data) return error ? <Failed error={error} retry={reload} /> : <Loading />;
  const f = filter.toLowerCase();
  const rows = data.filter((s) => `${s.title} ${s.name}`.toLowerCase().includes(f));
  const s = data.find((s) => selected.has(s.name));
  type Verb = "start" | "stop" | "restart" | "enable" | "disable";
  const run = async (s: Service, action: Verb) => {
    setWorking(action);
    try {
      await act(session, { op: "service_action", name: s.name, action });
      toast(`${s.title}: ${{ start: "started", stop: "stopped", restart: "restarted", enable: "starts with the machine", disable: "disabled" }[action]}`);
    } finally { setWorking(""); reload(); }
  };
  const quick = (action: Verb) => s && run(s, action).catch((e) => toast(String(e), true));
  const columns: Column<Service>[] = [
    { id: "title", title: "Service", width: "minmax(0,3fr)", cell: (s) => s.title, sort: byText((s) => s.title) },
    { id: "name", title: "Name", width: "minmax(0,2fr)", cell: (s) => <span className="mono dim">{s.name}</span>, sort: byText((s) => s.name) },
    { id: "state", title: "State", width: "120px", cell: (s) => <span className={`state ${s.state}`}>{STATE[s.state]}</span>, sort: byText((s) => s.state) },
    { id: "start", title: "Startup", width: "120px", cell: (s) => START[s.start], sort: byText((s) => s.start) },
  ];
  return (
    <div className="page fill">
      <div className="toolbar">
        <Filter value={filter} onChange={setFilter} label="Find a service" />
        <Button icon={<Play size={14} />} disabled={!s || s.state !== "stopped" || !!working} busy={working === "start"} onClick={() => quick("start")}>Start</Button>
        <Button icon={<Square size={13} />} disabled={!s || s.state !== "running" || !!working} busy={working === "stop"} onClick={() => setConfirm({ s: s!, action: "stop" })}>Stop</Button>
        <Button icon={<RotateCw size={14} />} disabled={!s || s.state !== "running" || !!working} busy={working === "restart"} onClick={() => setConfirm({ s: s!, action: "restart" })}>Restart</Button>
        <Button disabled={!s || s.start === "auto" || !!working} busy={working === "enable"} onClick={() => quick("enable")}>Start automatically</Button>
        <Button disabled={!s || s.start === "disabled" || !!working} busy={working === "disable"} onClick={() => setConfirm({ s: s!, action: "disable" })}>Disable</Button>
        <span className="grow" />
        <Button kind="quiet" icon={<RefreshCw size={15} />} busy={busy} onClick={reload}>Refresh</Button>
      </div>
      <Table label="Services" rows={rows} columns={columns} rowKey={(s) => s.name} initialSort="title" selected={selected} onSelect={(k) => setSelected(new Set([...k].slice(-1)))} empty="No service matches." />
      {confirm && <Confirm title={`${{ stop: "Stop", restart: "Restart", disable: "Disable" }[confirm.action]} ${confirm.s.title}?`} action={{ stop: "Stop", restart: "Restart", disable: "Disable" }[confirm.action]} onClose={() => setConfirm(null)} run={() => run(confirm.s, confirm.action)}
        text={/^(termservice|sshd?)$/i.test(confirm.s.name) ? { stop: "This is the normal way into the machine. People who are connected are cut off, and nobody can connect until it is started again.", restart: "People who are connected through it may be cut off for a moment.", disable: "This is the normal way into the machine. It will not come back after the next restart." }[confirm.action] : { stop: "Services that depend on it stop too.", restart: "Services that depend on it restart too.", disable: "It no longer starts with the machine. If it runs now, it keeps running until it is stopped." }[confirm.action]} />}
    </div>
  );
}

export function Processes({ session, active }: View) {
  const toast = useToast();
  const { data, error, busy, reload } = useLoad(() => query(session, "processes"), active, 5000);
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [end, setEnd] = useState<Process | null>(null);
  if (!data) return error ? <Failed error={error} retry={reload} /> : <Loading />;
  const f = filter.toLowerCase();
  const rows = data.filter((p) => `${p.name} ${p.path} ${p.user} ${p.pid}`.toLowerCase().includes(f));
  const p = data.find((p) => selected.has(String(p.pid)));
  const columns: Column<Process>[] = [
    { id: "name", title: "Process", width: "minmax(0,2fr)", cell: (p) => p.name, sort: byText((p) => p.name) },
    { id: "cpu", title: "CPU", width: "80px", right: true, cell: (p) => `${p.cpu.toFixed(1)}%`, sort: byNumber((p) => p.cpu) },
    { id: "memory", title: "Memory", width: "100px", right: true, cell: (p) => bytes(p.memory), sort: byNumber((p) => p.memory) },
    { id: "user", title: "User", width: "minmax(0,1fr)", cell: (p) => p.user, sort: byText((p) => p.user) },
    { id: "pid", title: "ID", width: "80px", right: true, cell: (p) => <span className="mono dim">{p.pid}</span>, sort: byNumber((p) => p.pid) },
    { id: "started", title: "Started", width: "180px", cell: (p) => when(p.started), sort: byNumber((p) => p.started) },
    { id: "path", title: "Program file", width: "minmax(0,3fr)", cell: (p) => <span className="mono dim" title={p.path}>{p.path}</span>, sort: byText((p) => p.path) },
  ];
  return (
    <div className="page fill">
      <div className="toolbar">
        <Filter value={filter} onChange={setFilter} label="Find by name, file, user or ID" />
        <Button kind="danger" disabled={!p} onClick={() => setEnd(p!)}>End process</Button>
        <span className="grow" />
        <span className="muted">{rows.length} processes</span>
        <Button kind="quiet" icon={<RefreshCw size={15} />} busy={busy} onClick={reload}>Refresh</Button>
      </div>
      <Table label="Processes" rows={rows} columns={columns} rowKey={(p) => String(p.pid)} selected={selected} onSelect={(k) => setSelected(new Set([...k].slice(-1)))} empty="No process matches." />
      {end && <Confirm title={`End ${end.name}?`} text={<>Unsaved work in it is lost. Ending a system process can restart the machine.{end.path && <p className="mono dim">{end.path}</p>}</>} action="End process" onClose={() => setEnd(null)} run={async () => { await act(session, { op: "kill_process", pid: end.pid }); toast(`${end.name} ended`); setSelected(new Set()); reload(); }} />}
    </div>
  );
}

export function ActivityLog({ session, active }: View) {
  const { data, error, busy, reload } = useLoad(() => query(session, "audit", { limit: 1000 }), active);
  const [filter, setFilter] = useState("");
  if (!data) return error ? <Failed error={error} retry={reload} /> : <Loading />;
  const f = filter.toLowerCase();
  const rows = data.map((e, i) => ({ ...e, key: String(i) })).filter((e) => `${e.event} ${e.peer}`.toLowerCase().includes(f));
  const columns: Column<AuditEntry & { key: string }>[] = [
    { id: "ok", title: "", width: "36px", cell: (e) => (e.ok ? <CircleCheck size={15} className="ok-text" aria-label="Worked" /> : <CircleAlert size={15} className="bad-text" aria-label="Failed" />) },
    { id: "time", title: "Time", width: "200px", cell: (e) => when(e.time) },
    { id: "peer", title: "From", width: "200px", cell: (e) => <span className="mono dim">{e.peer}</span> },
    { id: "event", title: "What happened", width: "minmax(0,1fr)", cell: (e) => <span title={e.event}>{e.event}</span> },
  ];
  return (
    <div className="page fill">
      <div className="toolbar"><Filter value={filter} onChange={setFilter} label="Find in the log" /><span className="grow" /><Button kind="quiet" icon={<RefreshCw size={15} />} busy={busy} onClick={reload}>Refresh</Button></div>
      <Table label="Activity" rows={rows} columns={columns} rowKey={(e) => e.key} empty={f ? "Nothing matches." : "Nothing has happened yet."} />
    </div>
  );
}
