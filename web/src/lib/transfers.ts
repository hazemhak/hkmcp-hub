import { useSyncExternalStore } from "react";
import { toast } from "sonner";
import { ApiError, api, csrfToken, errorText, queryClient } from "./api";
import { translate as t } from "./i18n";

export type Transfer = { id: number; name: string; machine: string; size: number; done: number; state: "running" | "done" | "failed" | "cancelled"; error?: string; stop: () => void };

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
  const id = add({ name: file.name, machine: machine.name, size: file.size, stop: () => x.abort() });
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

/**
 * The browser saves the file itself, as from any other site. Files put together in the page first arrive empty in some
 * browsers and with some download managers.
 */
export async function downloadFile(machine: { id: string }, path: string, name: string, size: number): Promise<void> {
  const url = `/native/targets/${machine.id}/download?path=${encodeURIComponent(path)}`;
  try {
    // A download cannot show why it failed, so the hub opens the file once before.
    const file = await api<{ size: number }>("GET", `${url}&check=true`);
    if (!file.size && size) throw new ApiError(0, "failed", t("The computer says that this file is empty now. Refresh the list and try again."));
  } catch (e) {
    toast.error(errorText(e));
    return;
  }
  const a = document.createElement("a");
  a.href = `/api/v1${url}`;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
}
