import { ExternalLink } from "lucide-react";
import { useCallback, useState } from "react";
import { toast } from "sonner";
import { api, useAction } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { Field } from "./common";
import { Button } from "./ui/button";
import { Dialog, DialogContent } from "./ui/dialog";
import { Input } from "./ui/input";

export type Started = { id: string; url: string; paste: boolean };

/** Reads the tools of a server that was just signed in, and says how many there are. */
export function useSignedIn() {
  const { t } = useI18n();
  const { run } = useAction();
  return useCallback(
    async (id: string) => {
      const r = await run(() => api<{ tools: number }>("POST", `/servers/${id}/refresh`));
      if (r) toast.success(t("Signed in. {n} tools are ready.", { n: r.tools }));
    },
    [run, t],
  );
}

/**
 * Takes the person to a service's login page. Services refuse to return to a plain home address,
 * so there the login returns to localhost and the person pastes the address into a dialog.
 */
export function useLogin() {
  const { t } = useI18n();
  const { busy, run } = useAction();
  const signedIn = useSignedIn();
  const [open, setOpen] = useState<Started | null>(null);
  const [text, setText] = useState("");

  const begin = (s: Started) => {
    if (!s.paste) return window.location.assign(s.url);
    setText("");
    setOpen(s);
  };
  const again = async (id: string, library: boolean) => {
    const r = await run(() => api<Omit<Started, "id">>("POST", `/servers/${id}/oauth?library=${library}`));
    if (r) begin({ ...r, id });
  };
  const finish = async () => {
    const r = await run(() => api<{ id: string }>("POST", "/oauth/finish", { url: text }));
    if (!r) return;
    setOpen(null);
    await signedIn(r.id);
  };

  const dialog = (
    <Dialog open={open !== null} onOpenChange={(o) => !o && setOpen(null)}>
      <DialogContent
        title={t("Sign in and paste the address")}
        description={t("Login pages do not return to home addresses, so you carry the answer back yourself. It takes one copy and paste.")}
        footer={
          <>
            <Button variant="outline" onClick={() => setOpen(null)}>{t("Cancel")}</Button>
            <Button type="submit" form="finish-login" busy={busy} disabled={!text.trim()}>{t("Finish sign-in")}</Button>
          </>
        }
      >
        <form
          id="finish-login"
          className="space-y-5"
          onSubmit={(e) => {
            e.preventDefault();
            void finish();
          }}
        >
          <ol className="list-decimal space-y-3 ps-5 text-sm marker:text-muted-foreground">
            <li>
              <p className="mb-2">{t("Open the login page, sign in and agree.")}</p>
              <Button asChild variant="outline">
                <a href={open?.url} target="_blank" rel="noreferrer">
                  <ExternalLink className="rtl:-scale-x-100" /> {t("Open the login page")}
                </a>
              </Button>
            </li>
            <li>{t("The browser then shows a page that does not load, or this hub's address on localhost. That is expected.")}</li>
            <li>{t("Copy the whole address from the address bar of that page and paste it here within ten minutes.")}</li>
          </ol>
          <Field label={t("Address of the page")}>
            {(id) => <Input id={id} value={text} onChange={(e) => setText(e.target.value)} placeholder="http://localhost:…/oauth/callback?code=…" className="ltr font-mono text-[13px]" autoComplete="off" spellCheck={false} />}
          </Field>
        </form>
      </DialogContent>
    </Dialog>
  );
  return { busy, begin, again, dialog };
}
