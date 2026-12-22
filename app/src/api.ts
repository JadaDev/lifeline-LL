import { Channel, invoke } from "@tauri-apps/api/core";

export type Machine = { id: string; name: string; host: string; port: number; platform: string; os: string; remembered: boolean };
export type Welcome = { hostname: string; os: string; platform: "windows" | "linux"; version: string; privileged: boolean };
export type Connected = { session: string; machine: string; welcome: Welcome };
export type Health = "ok" | "warn" | "broken";
export type Check = { id: string; title: string; health: Health; detail: string };
export type AccessReport = { kind: "RDP" | "SSH"; port: number; checks: Check[] };
export type RepairReport = { steps: { title: string; ok: boolean; detail: string }[]; after: AccessReport };
export type User = { name: string; full_name: string; enabled: boolean; locked: boolean; admin: boolean; remote: boolean; last_logon: number };
export type Service = { name: string; title: string; state: "running" | "stopped" | "pending"; start: "auto" | "manual" | "disabled" | "other" };
export type Process = { pid: number; name: string; path: string; user: string; cpu: number; memory: number; started: number };
export type Session = { id: number; user: string; state: string; console: boolean };
export type Overview = {
  cpu: number; cores: number; cpu_name: string; memory_total: number; memory_used: number; uptime: number;
  disks: { name: string; mount: string; total: number; free: number }[]; addresses: string[];
};
export type Entry = { name: string; path: string; dir: boolean; link: boolean; hidden: boolean; size: number; modified: number };
export type Listing = { path: string; parent: string | null; entries: Entry[] };
export type AuditEntry = { time: number; peer: string; event: string; ok: boolean };
export type Progress = { done: number; total: number; file: number; files: number };
export type Summary = { files: number; bytes: number; skipped: string[] };
export type Quality = "fast" | "balanced" | "sharp";
export type SavedLogin = { user: string; password: string; set: number };
export type SavedText = { label: string; text: string };
export type TransferJob =
  | { kind: "download"; path: string; dir: boolean; to: string }
  | { kind: "upload"; from: string; path: string; overwrite: boolean }
  | { kind: "zip"; items: { path: string; dir: boolean; size: number }[]; to: string };
export type Encoding = "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be" | "windows-1252";
export type TextFile = { text: string; encoding: Encoding; stamp: string };

type Replies = {
  overview: Overview; access_check: AccessReport; access_repair: RepairReport; users: User[]; services: Service[];
  processes: Process[]; sessions: Session[]; audit: AuditEntry[]; roots: string[]; list_dir: Listing;
};
type Actions =
  | { op: "set_password"; user: string; password: string }
  | { op: "enable_user"; user: string; enabled: boolean }
  | { op: "unlock_user"; user: string }
  | { op: "create_admin"; user: string; password: string }
  | { op: "service_action"; name: string; action: "start" | "stop" | "restart" | "enable" | "disable" }
  | { op: "kill_process"; pid: number }
  | { op: "sign_out_session"; id: number }
  | { op: "power"; action: "restart" | "shutdown" }
  | { op: "make_dir"; path: string }
  | { op: "rename"; from: string; to: string }
  | { op: "delete"; path: string };

export const query = <K extends keyof Replies>(session: string, op: K, args: object = {}) =>
  invoke<Replies[K]>("call", { session, request: { op, ...args } });
export const act = (session: string, request: Actions) => invoke<null>("call", { session, request });

/** A terminal or screen. The first byte of each packet tells messages (0) from data (1). */
export function streamChannel(onMessage: (m: any) => void, onData: (d: Uint8Array) => void) {
  const ch = new Channel<ArrayBuffer>();
  ch.onmessage = (buf) => {
    const b = new Uint8Array(buf);
    if (b[0] === 0) onMessage(JSON.parse(new TextDecoder().decode(b.subarray(1))));
    else onData(b.subarray(1));
  };
  return ch;
}

export const api = {
  machines: () => invoke<Machine[]>("machines"),
  rename: (id: string, name: string) => invoke("rename_machine", { id, name }),
  remove: (id: string) => invoke("remove_machine", { id }),
  probe: (host: string, port: number) => invoke<number>("probe", { host, port }),
  connect: (address: string, password: string, remember: boolean) => invoke<Connected>("connect", { address, password, remember }),
  connectSaved: (id: string) => invoke<Connected>("connect_saved", { id }),
  disconnect: (session: string) => invoke("disconnect", { session }),
  openShell: (session: string, shell: string, cols: number, rows: number, out: Channel<ArrayBuffer>) =>
    invoke<string>("open_shell", { session, shell, cols, rows, out }),
  shellWrite: (id: string, data: string) => invoke("shell_write", { id, data }),
  shellResize: (id: string, cols: number, rows: number) => invoke("shell_resize", { id, cols, rows }),
  openScreen: (session: string, target: number | null, quality: Quality, out: Channel<ArrayBuffer>) =>
    invoke<string>("open_screen", { session, target, quality, out }),
  screenInput: (id: string, inputs: object[]) => invoke("screen_input", { id, inputs }),
  closeStream: (id: string) => invoke("close_stream", { id }),
  transfer: (session: string, id: string, job: TransferJob, onProgress: (p: Progress) => void) => {
    const progress = new Channel<Progress>();
    progress.onmessage = onProgress;
    return invoke<Summary>("transfer", { session, id, job, progress });
  },
  cancelTransfer: (id: string) => invoke("cancel_transfer", { id }),
  readText: (session: string, path: string) => invoke<TextFile>("read_text", { session, path }),
  /** The file's new stamp, or null when it is no longer the one `stamp` belongs to and nothing was written. */
  saveText: (session: string, path: string, text: string, encoding: Encoding, stamp: string | null) =>
    invoke<string | null>("save_text", { session, path, text, encoding, stamp }),
  showFolder: (path: string) => invoke("show_folder", { path }),
  saveLogin: (machine: string, user: string, password: string) => invoke("save_login", { machine, user, password }),
  logins: (machine: string) => invoke<SavedLogin[]>("logins", { machine }),
  forgetLogin: (machine: string, user: string) => invoke("forget_login", { machine, user }),
  saveSnippet: (machine: string, label: string, text: string) => invoke("save_snippet", { machine, label, text }),
  snippets: (machine: string) => invoke<SavedText[]>("snippets", { machine }),
  forgetSnippet: (machine: string, label: string) => invoke("forget_snippet", { machine, label }),
};

export function bytes(n: number) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++; }
  return `${i === 0 || n >= 100 ? Math.round(n) : n.toFixed(1)} ${units[i]}`;
}

export function duration(s: number) {
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`;
}

const stamp = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
export const when = (t: number) => (t ? stamp.format(t * 1000) : "");
export const address = (m: { host: string; port: number }) => {
  const host = m.host.includes(":") ? `[${m.host}]` : m.host;
  return m.port === 47600 ? m.host : `${host}:${m.port}`;
};
