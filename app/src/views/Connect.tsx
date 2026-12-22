import { ArrowRight } from "lucide-react";
import { useState } from "react";
import { address, api, Connected, Machine } from "../api";
import { Button, Loading, PasswordField } from "../ui";

export default function Connect({ machine, busy, onConnected }: { machine?: Machine; busy: boolean; onConnected: (c: Connected) => void }) {
  const [host, setHost] = useState(machine ? address(machine) : "");
  const [password, setPassword] = useState("");
  const [remember, setRemember] = useState(machine?.remembered ?? false);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState("");
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setWorking(true);
    setError("");
    try { onConnected(await api.connect(host, password, remember)); } catch (e) { setError(String(e)); setWorking(false); }
  };
  if (busy) return <Loading text={`Connecting to ${machine!.name}`} />;
  return (
    <div className="connect">
      <form onSubmit={submit}>
        <h1>{machine ? `Connect to ${machine.name}` : "Connect to a machine"}</h1>
        <label className="field"><span>IP address or host name</span><input className="mono" autoFocus={!machine} value={host} spellCheck={false} placeholder="203.0.113.10" onChange={(e) => setHost(e.target.value)} /></label>
        <PasswordField label="LL password" value={password} onChange={setPassword} autoFocus={!!machine} />
        <label className="check"><input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />Remember the password on this computer</label>
        {error && <p className="error" role="alert">{error}</p>}
        <Button kind="primary" type="submit" className="large" busy={working} disabled={!host.trim() || !password}>Connect{!working && <ArrowRight size={16} />}</Button>
      </form>
      {!machine && (
        <aside>
          <h2>New server?</h2>
          <p>Put the receiver on it once, while you still have access.</p>
          <dl>
            <dt>Windows</dt>
            <dd>Copy <code>LL_RDP.exe</code> to the server, open it and choose <b>Install</b>.</dd>
            <dt>Linux</dt>
            <dd>Copy <code>LL_RDP_linux</code> to the server, then run <code>chmod +x LL_RDP_linux</code> and <code>sudo ./LL_RDP_linux install</code>.</dd>
            <dt>Provider firewall</dt>
            <dd>If your host has its own firewall panel, allow TCP port <code>47600</code>.</dd>
          </dl>
        </aside>
      )}
    </div>
  );
}
