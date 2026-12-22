import { CircleAlert, CircleCheck, Download, FileArchive, FolderOpen, Upload, X } from "lucide-react";
import { useCallback, useState } from "react";
import { api, bytes, Progress, Summary, TransferJob } from "../api";
import { Button } from "../ui";

type Item = { id: string; name: string; job: TransferJob; progress?: Progress; result?: Summary; error?: string; rate: number };
export type TransferQueue = { items: Item[]; start: (name: string, job: TransferJob) => Promise<boolean>; clear: () => void };
let counter = 0;

export function useTransfers(session: string): TransferQueue {
  const [items, setItems] = useState<Item[]>([]);
  const start = useCallback(async (name: string, job: TransferJob) => {
    const id = `transfer${++counter}`;
    const began = performance.now();
    const change = (c: Partial<Item>) => setItems((l) => l.map((i) => (i.id === id ? { ...i, ...c } : i)));
    setItems((l) => [...l, { id, name, job, rate: 0 }]);
    try {
      const result = await api.transfer(session, id, job, (p) => change({ progress: p, rate: p.done / ((performance.now() - began) / 1000) }));
      change({ result });
      return true;
    } catch (e) {
      change({ error: String(e) });
      return false;
    }
  }, [session]);
  const clear = useCallback(() => setItems((l) => l.filter((i) => !i.result && !i.error)), []);
  return { items, start, clear };
}

/** Where the result of a download is. An archive is named by its own path. */
const folder = (job: TransferJob) => (job.kind === "zip" ? job.to.replace(/[^\\/]+$/, "") : job.kind === "download" ? job.to : "");

function line(i: Item) {
  if (i.error) return i.error;
  if (i.result) {
    const { files, bytes: n, skipped } = i.result;
    return `${files === 1 ? "Done" : `${files} files`}, ${bytes(n)}${skipped.length ? `. ${skipped.length} could not be read` : ""}`;
  }
  const p = i.progress;
  if (!p) return "Starting";
  return `${bytes(p.done)} of ${bytes(p.total)}, ${bytes(i.rate)}/s${p.files > 1 ? `, file ${p.file} of ${p.files}` : ""}`;
}

export function Transfers({ items, clear }: TransferQueue) {
  if (!items.length) return null;
  const busy = items.some((i) => !i.result && !i.error);
  return (
    <aside className="transfers" aria-label="Transfers">
      <header><h3>Transfers</h3><Button kind="quiet" disabled={items.every((i) => !i.result && !i.error)} onClick={clear}>{busy ? "Clear finished" : "Close"}</Button></header>
      <ul>
        {[...items].reverse().map((i) => (
          <li key={i.id}>
            {i.error ? <CircleAlert size={16} className="bad-text" /> : i.result ? <CircleCheck size={16} className="ok-text" /> : i.job.kind === "download" ? <Download size={16} /> : i.job.kind === "zip" ? <FileArchive size={16} /> : <Upload size={16} />}
            <div>
              <b title={i.name}>{i.name}</b>
              {!i.result && !i.error && <div className="track"><i style={{ width: `${i.progress?.total ? (i.progress.done / i.progress.total) * 100 : 0}%` }} /></div>}
              <small title={i.result?.skipped.join("\n")}>{line(i)}</small>
            </div>
            {!i.result && !i.error && <button className="icon" aria-label={`Cancel ${i.name}`} title="Cancel" onClick={() => api.cancelTransfer(i.id)}><X size={15} /></button>}
            {i.result && i.job.kind !== "upload" && <button className="icon" aria-label="Show in folder" title="Show in folder" onClick={() => api.showFolder(folder(i.job))}><FolderOpen size={15} /></button>}
          </li>
        ))}
      </ul>
    </aside>
  );
}
