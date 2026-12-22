import { Check as Tick, CircleAlert, LogOut, TriangleAlert, Wrench, X } from "lucide-react";
import { useState } from "react";
import { act, bytes, duration, Health, query, RepairReport, Session, Welcome } from "../api";
import { Button, Confirm, Failed, Loading, useLoad, useToast } from "../ui";
import type { Tab, View } from "./Workspace";

const ICON: Record<Health, typeof Tick> = { ok: Tick, warn: TriangleAlert, broken: X };
const SAYS: Record<Health, string> = { ok: "Working", warn: "Check this", broken: "Broken" };

function Access({ session, active, go }: View & { go: (t: Tab) => void }) {
  const toast = useToast();
  const { data, error, reload, setData, busy } = useLoad(() => query(session, "access_check"), active, 20000);
  const [repair, setRepair] = useState<RepairReport>();
  const [working, setWorking] = useState(false);
  if (!data) return <section className="panel access">{error ? <Failed error={error} retry={reload} /> : <Loading text="Checking how this machine can be reached" />}</section>;

  const name = data.kind === "RDP" ? "Remote Desktop" : "SSH";
  const broken = data.checks.filter((c) => c.health === "broken");
  const warned = data.checks.some((c) => c.health === "warn");
  // An account cannot be fixed without choosing a password, so that needs the owner.
  const fixable = broken.some((c) => c.id !== "account") || data.checks.some((c) => c.id === "service" && c.health === "warn");
  const run = async () => {
    setWorking(true);
    try {
      const r = await query(session, "access_repair");
      setRepair(r);
      setData(r.after);
      if (r.after.checks.every((c) => c.health !== "broken")) toast(`${name} can be reached again`);
    } catch (e) { toast(String(e), true); }
    setWorking(false);
  };
  return (
    <section className="panel access">
      <header>
        <div>
          <h2>{broken.length ? `${name} can't be reached` : `${name} is ready`}</h2>
          <p>{broken.length ? `The way in breaks at: ${broken.map((c) => c.title.toLowerCase()).join(", ")}.` : warned ? "It works, with something to look at below." : `Every step from the network to the sign-in works on port ${data.port}.`}</p>
        </div>
        <div className="actions">
          <Button kind="quiet" busy={busy && !working} onClick={reload}>Check again</Button>
          {fixable && <Button kind="primary" icon={<Wrench size={15} />} busy={working} onClick={run}>{working ? "Repairing" : `Repair ${name}`}</Button>}
          {!fixable && broken.length > 0 && <Button kind="primary" onClick={() => go("accounts")}>Open Accounts</Button>}
        </div>
      </header>
      <ol className="lifeline">
        {data.checks.map((c) => {
          const Icon = ICON[c.health];
          return <li key={c.id} className={c.health}><i role="img" aria-label={SAYS[c.health]}><Icon size={14} strokeWidth={3} /></i><b>{c.title}</b><p>{c.detail}</p></li>;
        })}
      </ol>
      {repair && (
        <div className="steps">
          <h3>What the repair did</h3>
          {!repair.steps.length && <p>Nothing needed fixing.</p>}
          <ul>{repair.steps.map((s, i) => <li key={i} className={s.ok ? "ok" : "broken"}>{s.ok ? <Tick size={14} aria-label="Done" /> : <CircleAlert size={14} aria-label="Failed" />}<span>{s.title}{s.detail && <small>{s.detail}</small>}</span></li>)}</ul>
        </div>
      )}
    </section>
  );
}

function Meter({ name, used, text }: { name: string; used: number; text: string }) {
  const pct = Math.max(0, Math.min(100, used));
  const level = pct >= 95 ? "broken" : pct >= 85 ? "warn" : "";
  return (
    <div className={`meter ${level}`}>
      <div><span>{name}</span><b>{Math.round(pct)}%</b></div>
      <div className="track" role="meter" aria-label={name} aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100}><i style={{ width: `${pct}%` }} /></div>
      <small>{text}{level && <em>{level === "broken" ? "Almost full" : "Getting full"}</em>}</small>
    </div>
  );
}

export default function Overview(p: View & { welcome: Welcome; go: (t: Tab) => void }) {
  const { session, active, welcome } = p;
  const info = useLoad(() => query(session, "overview"), active, 4000);
  const sessions = useLoad(() => query(session, "sessions"), active, 15000);
  const [out, setOut] = useState<Session | null>(null);
  const o = info.data;
  return (
    <div className="overview">
      {info.error && o && <div className="banner"><CircleAlert size={16} /><span>{info.error} Trying again every few seconds.</span></div>}
      <Access {...p} />
      {!o ? (info.error ? <Failed error={info.error} retry={info.reload} /> : <Loading />) : (
        <div className="columns">
          <section className="panel">
            <h2>Load</h2>
            <div className="meters">
              <Meter name="Processor" used={o.cpu} text={`${o.cores} cores`} />
              <Meter name="Memory" used={(o.memory_used / o.memory_total) * 100} text={`${bytes(o.memory_used)} of ${bytes(o.memory_total)}`} />
              {o.disks.map((d) => <Meter key={d.mount} name={`Disk ${d.mount.replace(/\\$/, "")}`} used={(1 - d.free / d.total) * 100} text={`${bytes(d.free)} free of ${bytes(d.total)}`} />)}
            </div>
          </section>
          <div className="stack">
            <section className="panel">
              <h2>Machine</h2>
              <dl className="facts">
                <dt>Name</dt><dd>{welcome.hostname}</dd>
                <dt>Running for</dt><dd>{duration(o.uptime)}</dd>
                <dt>Processor</dt><dd>{o.cpu_name}</dd>
                <dt>Addresses</dt><dd className="mono">{o.addresses.map((a) => <div key={a}>{a}</div>)}</dd>
                <dt>Receiver</dt><dd>Version {welcome.version}</dd>
              </dl>
            </section>
            <section className="panel">
              <h2>Signed in</h2>
              {!sessions.data?.some((s) => s.user) && <p className="muted">Nobody is signed in.</p>}
              <ul className="people">
                {sessions.data?.filter((s) => s.user).map((s) => (
                  <li key={s.id}><span><b>{s.user}</b><small>{s.console ? "At the console" : "Remote session"}, {s.state}</small></span><Button kind="quiet" icon={<LogOut size={14} />} onClick={() => setOut(s)}>Sign out</Button></li>
                ))}
              </ul>
            </section>
          </div>
        </div>
      )}
      {out && <Confirm title={`Sign out ${out.user}?`} text="Programs in that session are closed, and unsaved work is lost." action="Sign out" onClose={() => setOut(null)} run={async () => { await act(session, { op: "sign_out_session", id: out.id }); setTimeout(sessions.reload, 1500); }} />}
    </div>
  );
}
