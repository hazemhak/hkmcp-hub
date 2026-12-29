import { useSyncExternalStore } from "react";
import { ApiError, csrfToken, queryClient } from "./api";
import { translate as t } from "./i18n";

export type Transfer = { id: number; kind: "upload" | "download"; name: string; machine: string; size: number; done: number; state: "running" | "done" | "failed" | "cancelled"; error?: string; stop: () => void };

// Outside the pages, so that a transfer goes on while somebody looks at another page.
let all: Transfer[] = [];
let next = 1;
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((l) => l());
const change = (id: number, p: Partial<Transfer>) => {
  all = all.map((x) => (x.id === id ? { ...x, ...p } : x));
  tell();
};
const add = (x: Omit<Transfer, "id" | "done" | "state">) => {
  const id = next++;
  all = [...all, { ...x, id, done: 0, state: "running" }];
  tell();
  return id;
};
export const useTransfers = () =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => all,
  );
export const forgetTransfers = () => {
  all = all.filter((x) => x.state === "running");
  tell();
};
// The browser asks before it closes the page in the middle of a transfer.
addEventListener("beforeunload", (e) => {
  if (all.some((x) => x.state === "running")) e.preventDefault();
});

const refresh = () => void queryClient.invalidateQueries({ queryKey: ["op", "files"] });
const problem = (status: number, text: string) => {
  let v: any = null;
  try {
    v = JSON.parse(text);
  } catch {
    /* not from the hub */
  }
  return new ApiError(status, v?.error?.code ?? "error", v?.error?.message ?? t("The transfer was interrupted"), v?.error);
};

/** Sends a file as it is read from the disk. `fetch` cannot tell how far an upload is, so this uses the older way. */
export function upload(machine: { id: string; name: string }, file: File, path: string, o: { overwrite?: boolean; backup?: boolean } = {}): Promise<void> {
  const x = new XMLHttpRequest();
  const id = add({ kind: "upload", name: file.name, machine: machine.name, size: file.size, stop: () => x.abort() });
  const q = new URLSearchParams({ path, overwrite: String(!!o.overwrite), backup: String(!!o.backup), confirm: String(!!o.overwrite) });
  return new Promise((ok, no) => {
    x.open("POST", `/api/v1/native/targets/${machine.id}/upload?${q}`);
    x.setRequestHeader("x-csrf-token", csrfToken());
    x.setRequestHeader("content-type", "application/octet-stream");
    x.upload.onprogress = (e) => change(id, { done: e.loaded });
    x.onload = () => {
      if (x.status < 300) {
        change(id, { state: "done", done: file.size });
        ok();
      } else {
        const e = problem(x.status, x.responseText);
        change(id, { state: "failed", error: e.message });
        no(e);
      }
      refresh();
    };
    x.onerror = () => {
      const e = problem(0, "");
      change(id, { state: "failed", error: e.message });
      no(e);
      refresh();
    };
    x.onabort = () => {
      change(id, { state: "cancelled" });
      ok();
      refresh();
    };
    x.send(file);
  });
}

/** Above this size the browser's own download is used, which does not need the memory. */
const IN_PAGE = 256 * 1024 * 1024;

export async function downloadFile(machine: { id: string; name: string }, path: string, name: string, size: number): Promise<void> {
  const url = `/api/v1/native/targets/${machine.id}/download?path=${encodeURIComponent(path)}`;
  const save = (href: string) => {
    const a = document.createElement("a");
    a.href = href;
    a.download = name;
    a.click();
  };
  if (size > IN_PAGE) return save(url);
  const stop = new AbortController();
  const id = add({ kind: "download", name, machine: machine.name, size, stop: () => stop.abort() });
  try {
    const r = await fetch(url, { signal: stop.signal, credentials: "same-origin" });
    if (!r.ok || !r.body) throw problem(r.status, await r.text());
    const parts: BlobPart[] = [];
    let done = 0;
    let told = 0;
    const reader = r.body.getReader();
    for (;;) {
      const { value, done: end } = await reader.read();
      if (end) break;
      parts.push(value);
      done += value.length;
      if (Date.now() - told > 100) {
        told = Date.now();
        change(id, { done });
      }
    }
    const href = URL.createObjectURL(new Blob(parts));
    save(href);
    setTimeout(() => URL.revokeObjectURL(href), 60_000);
    change(id, { state: "done", done, size: done });
  } catch (e) {
    if (stop.signal.aborted) change(id, { state: "cancelled" });
    else {
      change(id, { state: "failed", error: e instanceof ApiError ? e.message : t("The transfer was interrupted") });
      throw e instanceof ApiError ? e : problem(0, "");
    }
  }
}
