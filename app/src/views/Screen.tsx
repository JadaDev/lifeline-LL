import { ClipboardList, Keyboard, LogIn, Maximize, Minimize, Plus, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { act, api, AccessReport, Quality, query, SavedLogin, SavedText, streamChannel, User } from "../api";
import { combo, key } from "../keys";
import { Button, Loading, Modal, PasswordField, makePassword, useLoad, useToast } from "../ui";
import type { View } from "./Workspace";

function TypeText({ onClose, send }: { onClose: () => void; send: (text: string) => void }) {
  const [text, setText] = useState("");
  return (
    <Modal title="Type text on the machine" onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); send(text); onClose(); }}>
        <p className="body">LL Controller types this where the cursor is. It also works on the sign-in screen, where pasting does not.</p>
        <label className="field"><span>Text</span><textarea autoFocus rows={4} className="mono" spellCheck={false} value={text} onChange={(e) => setText(e.target.value)} /></label>
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" disabled={!text}>Type it</Button></footer>
      </form>
    </Modal>
  );
}

/** Get in without the old password: set a new one, remember it in the panel, then type it into
 * the sign-in screen. Also repairs Remote Desktop, so a changed port or blocked service is fixed too. */
function SignIn({ session, machineId, onClose, type }: { session: string; machineId: string; onClose: () => void; type: (text: string) => void }) {
  const toast = useToast();
  const users = useLoad(() => query(session, "users"), true);
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [save, setSave] = useState(true);
  const [fixRdp, setFixRdp] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  // Admins first; pick the first one that can already sign in.
  const list = (users.data ?? []).filter((u: User) => u.admin || u.remote).sort((a, b) => Number(b.admin) - Number(a.admin));
  useEffect(() => {
    if (user || !list.length) return;
    setUser((list.find((u) => u.enabled && !u.locked) ?? list[0]).name);
  }, [users.data]);
  // Offer the saved password for the chosen account, or a fresh strong one.
  useEffect(() => {
    if (!user) return;
    api.logins(machineId).then((saved) => setPassword(saved.find((l) => l.user.toLowerCase() === user.toLowerCase())?.password ?? makePassword()));
  }, [user]);

  const chosen = list.find((u) => u.name === user);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    try {
      await act(session, { op: "set_password", user, password });
      if (chosen?.locked) await act(session, { op: "unlock_user", user });
      if (!chosen?.enabled) await act(session, { op: "enable_user", user, enabled: true }).catch(() => {});
      if (save) await api.saveLogin(machineId, user, password).catch(() => {});
      if (fixRdp) {
        const r = await query(session, "access_repair").catch(() => null) as { after: AccessReport } | null;
        if (r) {
          const bad = r.after.checks.filter((c) => c.health === "broken");
          toast(bad.length ? `Remote Desktop: ${bad[0].detail}` : `Remote Desktop is open on port ${r.after.port}`, bad.length > 0);
        }
      }
      // Clear any stuck keys, type the password into the focused box, then Enter.
      type(password);
      toast(`Password set for ${user}${save ? " and saved in the panel" : ""}. Signing in…`);
      onClose();
    } catch (e) { setError(String(e)); setBusy(false); }
  };

  return (
    <Modal title="Sign in without the old password" onClose={onClose}>
      <form onSubmit={submit}>
        <p className="body">This sets a new password for the account (the old one is not needed), types it into the sign-in screen, and opens Remote Desktop. The password is saved here so you have it.</p>
        <label className="field">
          <span>Account</span>
          <select value={user} onChange={(e) => setUser(e.target.value)}>
            {list.map((u) => <option key={u.name} value={u.name}>{u.name}{u.admin ? " — administrator" : ""}{u.enabled ? "" : " (disabled)"}{u.locked ? " (locked)" : ""}</option>)}
          </select>
        </label>
        <PasswordField label="New password" value={password} onChange={setPassword} generate />
        <label className="check"><input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} /><span>Save this password in the panel</span></label>
        <label className="check"><input type="checkbox" checked={fixRdp} onChange={(e) => setFixRdp(e.target.checked)} /><span>Also fix Remote Desktop (detect the port, open the firewall, start it)</span></label>
        <p className="body dim">On the screen, the password box should be selected (it usually is). If nothing happens, click it and press Sign in again.</p>
        {error && <p className="error">{error}</p>}
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" busy={busy} disabled={!user || !password}>Set password & sign in</Button></footer>
      </form>
    </Modal>
  );
}

/** Save a named text (like the Windows password) to type on the screen later with one click. */
function AddSnippet({ machineId, onClose, done }: { machineId: string; onClose: () => void; done: () => void }) {
  const [label, setLabel] = useState("");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    try { await api.saveSnippet(machineId, label.trim(), text); done(); onClose(); }
    catch (e) { setError(String(e)); setBusy(false); }
  };
  return (
    <Modal title="Save text to type" onClose={onClose}>
      <form onSubmit={save}>
        <p className="body">Save text you type often — like the Windows password — so you can send it to the screen with one click. It is stored encrypted on this computer.</p>
        <label className="field"><span>Name</span><input autoFocus value={label} spellCheck={false} placeholder="e.g. Administrator password" onChange={(e) => setLabel(e.target.value)} /></label>
        <label className="field"><span>Text</span><textarea rows={3} className="mono" spellCheck={false} value={text} onChange={(e) => setText(e.target.value)} /></label>
        {error && <p className="error">{error}</p>}
        <footer><Button onClick={onClose}>Cancel</Button><Button kind="primary" type="submit" busy={busy} disabled={!label.trim() || !text}>Save</Button></footer>
      </form>
    </Modal>
  );
}

export default function Screen({ session, active, machineId, full, setFull }: View & { full: boolean; setFull: (on: boolean) => void }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const stream = useRef("");
  const [target, setTarget] = useState<number | null>(null);
  const [quality, setQuality] = useState<Quality>("balanced");
  const [status, setStatus] = useState<"wait" | "live" | "end">("wait");
  const [message, setMessage] = useState("");
  const [attempt, setAttempt] = useState(0);
  const [typing, setTyping] = useState(false);
  const [signing, setSigning] = useState(false);
  const sessions = useLoad(() => query(session, "sessions"), active, 10000);
  const snips = useLoad(() => api.snippets(machineId), active);
  const pwds = useLoad(() => api.logins(machineId), active);
  const [menu, setMenu] = useState(false);
  const [adding, setAdding] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!menu) return;
    const close = (e: MouseEvent) => { if (!menuRef.current?.contains(e.target as Node)) setMenu(false); };
    addEventListener("mousedown", close);
    return () => removeEventListener("mousedown", close);
  }, [menu]);

  useEffect(() => {
    if (!active) return;
    let gone = false, id = "";
    setStatus("wait");
    setMessage("");
    // Pictures are decoded in parallel but drawn strictly in order.
    let line = Promise.resolve();
    const frame = (b: Uint8Array) => {
      const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
      if (v.getUint8(0) !== 1) return;
      const seq = v.getUint32(1, true), count = v.getUint16(5, true);
      let at = 7;
      const parts = Array.from({ length: count }, () => {
        const x = v.getUint16(at, true), y = v.getUint16(at + 2, true), size = v.getUint32(at + 8, true);
        const jpeg = b.slice(at + 12, at + 12 + size);
        at += 12 + size;
        return createImageBitmap(new Blob([jpeg], { type: "image/jpeg" })).then((image) => ({ x, y, image }));
      });
      line = line.then(async () => {
        const drawn = await Promise.all(parts);
        const ctx = canvas.current?.getContext("2d", { alpha: false });
        for (const p of drawn) { ctx?.drawImage(p.image, p.x, p.y); p.image.close(); }
        if (!gone) setStatus("live");
      }).catch(() => {}).finally(() => { if (!gone && id) api.screenInput(id, [{ t: "ack", seq }]).catch(() => {}); });
    };
    const out = streamChannel((m) => {
      if (gone) return;
      if (m.t === "size") line = line.then(() => { const c = canvas.current; if (c) { c.width = m.width; c.height = m.height; } });
      // In line behind the pictures: one still being decoded would otherwise show the
      // screen as live again after the connection is gone.
      else line = line.then(() => {
        if (gone) return;
        setMessage((x) => (m.t === "error" ? m.message : x || "The connection was closed."));
        setStatus("end");
      });
    }, frame);
    // Frames can arrive before the call returns; acknowledging them waits for the id.
    line = line.then(async () => {
      try {
        const s = await api.openScreen(session, target, quality, out);
        if (gone) { api.closeStream(s); return; }
        id = stream.current = s;
      } catch (e) { if (!gone) { setMessage(String(e)); setStatus("end"); } }
    });
    return () => { gone = true; stream.current = ""; if (id) api.closeStream(id); };
  }, [active, session, target, attempt]);

  // ---- input ----
  const queue = useRef<object[]>([]);
  const sending = useRef(false);
  const flush = async () => {
    if (sending.current) return;
    sending.current = true;
    while (queue.current.length && stream.current) {
      const batch = queue.current;
      queue.current = [];
      await api.screenInput(stream.current, batch).catch(() => {});
    }
    queue.current = [];
    sending.current = false;
  };
  const send = (...inputs: object[]) => {
    for (const i of inputs as { t: string }[]) {
      const last = queue.current[queue.current.length - 1] as { t: string } | undefined;
      // Only the newest position matters while earlier ones still wait.
      if (i.t === "move" && last?.t === "move") queue.current.pop();
      queue.current.push(i);
    }
    flush();
  };
  const at = (e: { clientX: number; clientY: number }) => {
    const r = canvas.current!.getBoundingClientRect();
    const part = (v: number) => Math.round(Math.max(0, Math.min(1, v)) * 65535);
    return { t: "move", x: part((e.clientX - r.left) / r.width), y: part((e.clientY - r.top) / r.height) };
  };
  // React attaches wheel handlers as passive, which would let the page scroll too.
  useEffect(() => {
    const c = canvas.current!;
    const wheel = (e: WheelEvent) => { e.preventDefault(); send({ t: "wheel", dx: Math.round(e.deltaX), dy: Math.round(-e.deltaY) }); };
    c.addEventListener("wheel", wheel, { passive: false });
    return () => c.removeEventListener("wheel", wheel);
  }, []);
  const press = (down: boolean) => (e: React.KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const k = key(e.code, down);
    if (k) send(k);
  };
  const tap = (...inputs: object[]) => { send(...inputs); canvas.current?.focus(); };
  const typeText = (t: string) => { tap({ t: "text", text: t }); setMenu(false); };
  const forgetSnip = async (label: string) => { await api.forgetSnippet(machineId, label).catch(() => {}); snips.reload(); };
  const live = status === "live";
  return (
    <div className="page fill screen">
      <div className="toolbar">
        <select aria-label="Session" value={target ?? ""} onChange={(e) => setTarget(e.target.value ? Number(e.target.value) : null)}>
          <option value="">Main screen</option>
          {sessions.data?.filter((s) => !s.console && s.state === "active").map((s) => <option key={s.id} value={s.id}>{s.user || "Remote session"} (session {s.id})</option>)}
        </select>
        <select aria-label="Picture quality" value={quality} onChange={(e) => { const q = e.target.value as Quality; setQuality(q); send({ t: "quality", quality: q }); }}>
          <option value="fast">Fast</option><option value="balanced">Balanced</option><option value="sharp">Sharp</option>
        </select>
        <Button disabled={!live} onClick={() => tap({ t: "secure_attention" })}>Ctrl+Alt+Del</Button>
        <Button disabled={!live} onClick={() => tap(...combo("MetaLeft"))}>Win</Button>
        <Button disabled={!live} onClick={() => tap(...combo("AltLeft", "Tab"))}>Alt+Tab</Button>
        <Button disabled={!live} onClick={() => tap(...combo("ControlLeft", "ShiftLeft", "Escape"))}>Task Manager</Button>
        <Button disabled={!live} icon={<Keyboard size={15} />} onClick={() => setTyping(true)}>Type text</Button>
        <div className="menu-anchor" ref={menuRef}>
          <Button icon={<ClipboardList size={15} />} onClick={() => setMenu((v) => !v)}>Saved text</Button>
          {menu && (
            <div className="menu wide">
              {!!pwds.data?.length && <div className="menu-label">Passwords</div>}
              {pwds.data?.map((l: SavedLogin) => <button key={"p" + l.user} disabled={!live} onClick={() => typeText(l.password)}>{l.user}</button>)}
              {!!snips.data?.length && <div className="menu-label">Saved text</div>}
              {snips.data?.map((s: SavedText) => (
                <div key={s.label} className="menu-row">
                  <button disabled={!live} onClick={() => typeText(s.text)}>{s.label}</button>
                  <button className="icon" aria-label={`Delete ${s.label}`} onClick={() => forgetSnip(s.label)}><Trash2 size={14} /></button>
                </div>
              ))}
              {!pwds.data?.length && !snips.data?.length && <div className="menu-empty">Nothing saved yet.</div>}
              <button className="add-row" onClick={() => { setMenu(false); setAdding(true); }}><Plus size={14} />Add text…</button>
            </div>
          )}
        </div>
        <Button kind="primary" disabled={!live} icon={<LogIn size={15} />} onClick={() => setSigning(true)}>Sign in</Button>
        <span className="grow" />
        <Button icon={full ? <Minimize size={15} /> : <Maximize size={15} />} onClick={() => setFull(!full)}>{full ? "Leave full screen" : "Full screen"}</Button>
      </div>
      <div className="stage">
        <canvas ref={canvas} tabIndex={0} aria-label="Remote screen" className={live ? "" : "dimmed"}
          onMouseMove={(e) => send(at(e))}
          onMouseDown={(e) => { e.preventDefault(); canvas.current!.focus(); send(at(e), { t: "button", button: e.button, down: true }); }}
          onMouseUp={(e) => { e.preventDefault(); send(at(e), { t: "button", button: e.button, down: false }); }}
          onMouseLeave={(e) => { if (e.buttons) send({ t: "release_keys" }); }}
          onKeyDown={press(true)} onKeyUp={press(false)} onBlur={() => send({ t: "release_keys" })} />
        {status === "wait" && <div className="over"><Loading text="Waiting for the picture" /></div>}
        {status === "end" && <div className="over"><div className="note"><p>{message}</p><Button kind="primary" onClick={() => setAttempt(attempt + 1)}>Connect again</Button></div></div>}
      </div>
      {typing && <TypeText onClose={() => { setTyping(false); }} send={(text) => tap({ t: "text", text })} />}
      {adding && <AddSnippet machineId={machineId} onClose={() => setAdding(false)} done={() => snips.reload()} />}
      {signing && <SignIn session={session} machineId={machineId} onClose={() => setSigning(false)}
        type={(text) => tap({ t: "release_keys" }, { t: "text", text }, key("Enter", true)!, key("Enter", false)!)} />}
    </div>
  );
}
