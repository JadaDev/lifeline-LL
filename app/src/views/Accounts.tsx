import { Copy, Eye, EyeOff, KeyRound, Lock, LockOpen, RefreshCw, ShieldCheck, Trash2, UserCheck, UserPlus, UserX } from "lucide-react";
import { useState } from "react";
import { act, api, query, SavedLogin, User, when } from "../api";
import { Button, Confirm, Failed, Loading, Modal, PasswordField, useLoad, useToast } from "../ui";
import type { View } from "./Workspace";

function SetPassword({ user, session, machineId, windows, onClose, done }: { user: User; session: string; machineId: string; windows: boolean; onClose: () => void; done: () => void }) {
  const toast = useToast();
  const [password, setPassword] = useState("");
  const [save, setSave] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    try {
      await act(session, { op: "set_password", user: user.name, password });
      if (user.locked) await act(session, { op: "unlock_user", user: user.name });
      if (save) await api.saveLogin(machineId, user.name, password).catch(() => {});
      toast(`New password set for ${user.name}${save ? " and saved in the panel" : ""}`);
      done();
      onClose();
    } catch (e) { setError(String(e)); setBusy(false); }
  };
  return (
    <Modal title={`New password for ${user.name}`} onClose={onClose}>
      <form onSubmit={submit}>
        <p className="body">The old password is not needed.{user.locked && " This also unlocks the account."} If services or scheduled tasks sign in with this account, give them the new password too.{windows && " Passwords saved in that account's browser and files it encrypted with Windows (EFS) can become unreadable."}</p>
        <PasswordField label="New password" value={password} onChange={setPassword} generate autoFocus />
        <label className="check"><input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} /><span>Save this password in the panel</span></label>
        {error && <p className="error">{error}</p>}
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" busy={busy} disabled={!password}>Set password</Button></footer>
      </form>
    </Modal>
  );
}

/** The password remembered for an account, shown in the panel so the owner always has it. */
function Saved({ login, onForget }: { login: SavedLogin; onForget: () => void }) {
  const toast = useToast();
  const [shown, setShown] = useState(false);
  return (
    <div className="saved">
      <KeyRound size={13} />
      <code>{shown ? login.password : "••••••••••"}</code>
      <button className="icon" title={shown ? "Hide" : "Show"} aria-label={shown ? "Hide saved password" : "Show saved password"} onClick={() => setShown(!shown)}>{shown ? <EyeOff size={14} /> : <Eye size={14} />}</button>
      <button className="icon" title="Copy" aria-label="Copy saved password" onClick={() => navigator.clipboard.writeText(login.password).then(() => toast("Password copied"))}><Copy size={14} /></button>
      <button className="icon" title="Forget" aria-label="Forget saved password" onClick={onForget}><Trash2 size={14} /></button>
    </div>
  );
}

function CreateAdmin({ session, onClose, done }: { session: string; onClose: () => void; done: () => void }) {
  const toast = useToast();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    try {
      await act(session, { op: "create_admin", user: name.trim(), password });
      toast(`Administrator ${name.trim()} created`);
      done();
      onClose();
    } catch (e) { setError(String(e)); setBusy(false); done(); }
  };
  return (
    <Modal title="New administrator" onClose={onClose}>
      <form onSubmit={submit}>
        <label className="field"><span>Name</span><input autoFocus value={name} spellCheck={false} onChange={(e) => setName(e.target.value)} /></label>
        <PasswordField label="Password" value={password} onChange={setPassword} generate />
        {error && <p className="error">{error}</p>}
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" busy={busy} disabled={!name.trim() || !password}>Create administrator</Button></footer>
      </form>
    </Modal>
  );
}

export default function Accounts({ session, active, machineId, windows }: View) {
  const toast = useToast();
  const { data, error, busy, reload } = useLoad(() => query(session, "users"), active);
  const saved = useLoad(() => api.logins(machineId), active);
  const [dialog, setDialog] = useState<{ kind: "password" | "disable"; user: User } | { kind: "create" } | null>(null);
  const quick = async (request: Parameters<typeof act>[1], said: string) => {
    try { await act(session, request); toast(said); } catch (e) { toast(String(e), true); }
    reload();
  };
  const reloadAll = () => { reload(); saved.reload(); };
  const forget = async (user: string) => { await api.forgetLogin(machineId, user).catch(() => {}); saved.reload(); };
  if (!data) return error ? <Failed error={error} retry={reload} /> : <Loading />;
  return (
    <div className="page">
      <div className="toolbar">
        <Button kind="primary" icon={<UserPlus size={15} />} onClick={() => setDialog({ kind: "create" })}>New administrator</Button>
        <span className="grow" />
        <Button kind="quiet" icon={<RefreshCw size={15} />} busy={busy} onClick={reloadAll}>Refresh</Button>
      </div>
      <ul className="accounts">
        {data.map((u) => (
          <li key={u.name} className={u.enabled ? "" : "off"}>
            <span className="avatar" aria-hidden>{u.name.slice(0, 1).toUpperCase()}</span>
            <div className="who">
              <b>{u.name}</b>
              <small>{[u.full_name !== u.name && u.full_name, u.last_logon ? `Last sign-in ${when(u.last_logon)}` : windows && "Never signed in"].filter(Boolean).join(", ")}</small>
              {saved.data?.filter((l) => l.user.toLowerCase() === u.name.toLowerCase()).map((l) => <Saved key={l.user} login={l} onForget={() => forget(u.name)} />)}
            </div>
            <div className="tags">
              {u.admin && <span className="tag"><ShieldCheck size={13} />Administrator</span>}
              {u.locked && <span className="tag bad"><Lock size={13} />{windows ? "Locked" : "No password sign-in"}</span>}
              {!u.enabled && <span className="tag">Disabled</span>}
            </div>
            <div className="actions">
              {u.locked && <Button kind="quiet" icon={<LockOpen size={15} />} onClick={() => quick({ op: "unlock_user", user: u.name }, `${u.name} unlocked`)}>Unlock</Button>}
              {u.enabled ? <Button kind="quiet" icon={<UserX size={15} />} onClick={() => setDialog({ kind: "disable", user: u })}>Disable</Button>
                : <Button kind="quiet" icon={<UserCheck size={15} />} onClick={() => quick({ op: "enable_user", user: u.name, enabled: true }, `${u.name} enabled`)}>Enable</Button>}
              <Button icon={<KeyRound size={15} />} onClick={() => setDialog({ kind: "password", user: u })}>Set password</Button>
            </div>
          </li>
        ))}
      </ul>
      {dialog?.kind === "password" && <SetPassword user={dialog.user} session={session} machineId={machineId} windows={windows} onClose={() => setDialog(null)} done={reloadAll} />}
      {dialog?.kind === "create" && <CreateAdmin session={session} onClose={() => setDialog(null)} done={reload} />}
      {dialog?.kind === "disable" && <Confirm title={`Disable ${dialog.user.name}?`} text="Nobody can sign in with this account until you enable it again. Its files stay." action="Disable" onClose={() => setDialog(null)} run={async () => { await act(session, { op: "enable_user", user: dialog.user.name, enabled: false }); reload(); }} />}
    </div>
  );
}
