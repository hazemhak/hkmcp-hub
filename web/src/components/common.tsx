import { AlertTriangle, Check, Copy, Eye, EyeOff, Info, type LucideIcon, Plus, RotateCw, Search, X } from "lucide-react";
import { AlertDialog as A } from "radix-ui";
import { createContext, type ReactNode, useCallback, useContext, useId, useRef, useState } from "react";
import { toast } from "sonner";
import type { ServerState } from "@/lib/api";
import { ago, dateTime } from "@/lib/format";
import { mark, translate as t } from "@/lib/i18n";
import { cn, copyText } from "@/lib/utils";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Tip } from "./ui/controls";
import { Input } from "./ui/input";

export function PageHeader({ title, hint, children }: { title: ReactNode; hint?: ReactNode; children?: ReactNode }) {
  return (
    <div className="mb-5 flex flex-wrap items-end justify-between gap-3">
      <div className="min-w-0">
        <h1 className="text-xl font-semibold tracking-tight break-words">{title}</h1>
        {hint && <p className="mt-1 max-w-[70ch] text-sm text-muted-foreground">{hint}</p>}
      </div>
      {children && <div className="flex flex-wrap items-center gap-2">{children}</div>}
    </div>
  );
}

export function Empty({ icon: Icon, title, children }: { icon: LucideIcon; title: string; children?: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-3 px-6 py-14 text-center">
      <span className="rounded-xl bg-muted p-3 text-muted-foreground">
        <Icon className="size-5" />
      </span>
      <p className="font-medium">{title}</p>
      {children && <div className="flex max-w-md flex-col items-center gap-3 text-sm text-muted-foreground">{children}</div>}
    </div>
  );
}

export function Notice({ tone = "info", children, className }: { tone?: "info" | "warning" | "bad"; children: ReactNode; className?: string }) {
  const Icon = tone === "info" ? Info : AlertTriangle;
  return (
    <div
      role={tone === "bad" ? "alert" : undefined}
      className={cn(
        "flex gap-2.5 rounded-lg px-3 py-2.5 text-sm",
        tone === "info" && "bg-accent text-accent-foreground",
        tone === "warning" && "bg-[var(--warning-mark)]/15",
        tone === "bad" && "bg-[var(--critical-mark)]/10",
        className,
      )}
    >
      <Icon className={cn("mt-0.5 size-4 shrink-0", tone === "warning" && "text-warning", tone === "bad" && "text-destructive")} />
      <div className="min-w-0 flex-1 space-y-1 break-words">{children}</div>
    </div>
  );
}

export function Loading({ rows = 4 }: { rows?: number }) {
  return (
    <div className="space-y-3 p-4" role="status" aria-label={t("Loading")}>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} className="h-9 animate-pulse rounded-lg bg-muted" />
      ))}
    </div>
  );
}

/** Text whose web addresses can be opened. */
export function WithLinks({ text }: { text: string }) {
  return text.split(/(https:\/\/[^\s;]+)/).map((part, i) =>
    i % 2 ? (
      <a key={i} href={part} target="_blank" rel="noreferrer" dir="ltr" className="font-medium break-all underline underline-offset-4">
        {part}
      </a>
    ) : (
      part
    ),
  );
}

/** Shows the loading and error states of a query, or its data. */
export function Loaded<T>({ query, children, rows }: { query: { data?: T; error: Error | null; refetch: () => unknown }; children: (data: T) => ReactNode; rows?: number }) {
  if (query.data !== undefined) return <>{children(query.data)}</>;
  if (query.error)
    return (
      <div className="p-4">
        <Notice tone="bad">
          <p>{query.error.message}</p>
          <Button size="sm" variant="outline" onClick={() => query.refetch()}>
            <RotateCw /> {t("Try again")}
          </Button>
        </Notice>
      </div>
    );
  return <Loading rows={rows} />;
}

export function Time({ at, className }: { at: number | string | null | undefined; className?: string }) {
  if (at == null) return <span className={className}>{t("never")}</span>;
  return (
    <time dateTime={new Date(at).toISOString()} title={dateTime(at)} className={cn("whitespace-nowrap", className)}>
      {ago(at)}
    </time>
  );
}

export function CopyButton({ text, label, className }: { text: string; label?: string; className?: string }) {
  const [done, setDone] = useState(false);
  const button = (
    <Button
      variant={label ? "outline" : "ghost"}
      size={label ? "sm" : "icon-sm"}
      className={className}
      aria-label={label ?? t("Copy")}
      onClick={async () => {
        try {
          await copyText(text);
          setDone(true);
          setTimeout(() => setDone(false), 1500);
        } catch {
          toast.error(t("Your browser blocked copying. Select the text and copy it."));
        }
      }}
    >
      {done ? <Check className="text-good" /> : <Copy />}
      {label}
    </Button>
  );
  return label ? button : <Tip text={t("Copy")}>{button}</Tip>;
}

export function CodeBlock({ code, className }: { code: string; className?: string }) {
  return (
    <div className={cn("group relative rounded-lg border bg-muted/60", className)}>
      <pre className="max-h-80 overflow-auto p-3 pr-11 font-mono text-[12.5px] leading-relaxed break-all whitespace-pre-wrap">{code}</pre>
      <CopyButton text={code} className="absolute top-1.5 right-1.5 bg-muted" />
    </div>
  );
}

export function Field({ label, hint, error, required, badge, children }: { label: ReactNode; hint?: ReactNode; error?: string; required?: boolean; badge?: ReactNode; children: (id: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="space-y-1.5">
      <label htmlFor={id} className="flex flex-wrap items-center gap-2 text-sm font-medium">
        <span className={cn(required && "after:text-destructive after:content-['_*']")}>{label}</span>
        {badge}
      </label>
      {children(id)}
      {hint && <p className="text-[13px] text-muted-foreground">{hint}</p>}
      {error && <p className="text-[13px] text-destructive">{error}</p>}
    </div>
  );
}

/** A setting on one line: text at the start, the control at the end. */
export function Row({ label, hint, badge, children }: { label: ReactNode; hint?: ReactNode; badge?: ReactNode; children: (id: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="flex items-start justify-between gap-6 py-3">
      <label htmlFor={id} className="min-w-0 cursor-pointer">
        <span className="flex flex-wrap items-center gap-2 text-sm font-medium">
          {label}
          {badge}
        </span>
        {hint && <span className="mt-0.5 block text-[13px] text-muted-foreground">{hint}</span>}
      </label>
      {children(id)}
    </div>
  );
}

export function PasswordInput({ className, ...props }: React.ComponentProps<"input">) {
  const [shown, setShown] = useState(false);
  return (
    <div className={cn("relative", className)}>
      <Input type={shown ? "text" : "password"} className="ltr pe-10" {...props} />
      <button
        type="button"
        onClick={() => setShown(!shown)}
        className="absolute inset-y-0 end-0 grid w-9 place-items-center rounded-lg text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        aria-label={shown ? t("Hide") : t("Show")}
      >
        {shown ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
      </button>
    </div>
  );
}

export function SearchInput({ value, onChange, placeholder, className }: { value: string; onChange: (v: string) => void; placeholder: string; className?: string }) {
  return (
    <div className={cn("relative w-full sm:w-72", className)}>
      <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
      <Input type="search" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} aria-label={placeholder} className="ps-9" />
    </div>
  );
}

/** A list of short texts, edited one line at a time. */
export function ListEditor({ id, value, onChange, placeholder, addLabel }: { id?: string; value: string[]; onChange: (v: string[]) => void; placeholder?: string; addLabel?: string }) {
  return (
    <div className="space-y-2">
      {value.map((v, i) => (
        <div key={i} className="flex gap-2">
          <Input id={i === 0 ? id : undefined} value={v} placeholder={placeholder} aria-label={placeholder} className="ltr font-mono text-[13px]" onChange={(e) => onChange(value.map((x, j) => (j === i ? e.target.value : x)))} />
          <Button variant="ghost" size="icon" aria-label={t("Remove")} onClick={() => onChange(value.filter((_, j) => j !== i))}>
            <X />
          </Button>
        </div>
      ))}
      <Button id={value.length ? undefined : id} variant="outline" size="sm" onClick={() => onChange([...value, ""])}>
        <Plus /> {addLabel ?? t("Add")}
      </Button>
    </div>
  );
}

const states: Record<ServerState, { label: string; tone: "good" | "neutral" | "warning" | "bad"; dot: string }> = {
  online: { label: mark("Online"), tone: "good", dot: "bg-[var(--good-mark)]" },
  sleeping: { label: mark("Sleeping"), tone: "neutral", dot: "bg-[var(--series-1)]" },
  connecting: { label: mark("Connecting"), tone: "warning", dot: "bg-[var(--warning-mark)] animate-pulse" },
  error: { label: mark("Error"), tone: "bad", dot: "bg-[var(--critical-mark)]" },
  auth_required: { label: mark("Sign-in needed"), tone: "warning", dot: "bg-[var(--warning-mark)]" },
  disabled: { label: mark("Off"), tone: "neutral", dot: "bg-muted-foreground/50" },
};
export function StateBadge({ state }: { state: ServerState }) {
  const s = states[state];
  const badge = (
    <Badge tone={s.tone}>
      <span className={cn("size-1.5 rounded-full", s.dot)} /> {t(s.label)}
    </Badge>
  );
  return state === "sleeping" ? <Tip text={t("Not running now. It starts by itself on the next request.")}>{badge}</Tip> : badge;
}

type Ask = { title: string; text?: ReactNode; action: string; danger?: boolean };
const ConfirmContext = createContext<(a: Ask) => Promise<boolean>>(async () => false);
export const useConfirm = () => useContext(ConfirmContext);
export function ConfirmProvider({ children }: { children: ReactNode }) {
  const [ask, setAsk] = useState<Ask | null>(null);
  const [open, setOpen] = useState(false);
  const answer = useRef<(v: boolean) => void>(undefined);
  const confirm = useCallback((a: Ask) => {
    setAsk(a);
    setOpen(true);
    return new Promise<boolean>((r) => {
      answer.current = r;
    });
  }, []);
  const close = (v: boolean) => {
    answer.current?.(v);
    answer.current = undefined;
    setOpen(false);
  };
  return (
    <ConfirmContext.Provider value={confirm}>
      {children}
      <A.Root open={open} onOpenChange={(o) => !o && close(false)}>
        <A.Portal>
          <A.Overlay className="fixed inset-0 z-60 bg-black/45" />
          <A.Content className="fixed start-1/2 top-1/2 z-60 w-[calc(100vw-2rem)] max-w-md -translate-x-1/2 -translate-y-1/2 rounded-xl border bg-popover p-5 shadow-xl rtl:translate-x-1/2">
            <A.Title className="text-base font-semibold">{ask?.title}</A.Title>
            <A.Description asChild>
              <div className="mt-2 text-sm break-words text-muted-foreground">{ask?.text}</div>
            </A.Description>
            <div className="mt-5 flex justify-end gap-2">
              <A.Cancel asChild>
                <Button variant="outline">{t("Cancel")}</Button>
              </A.Cancel>
              <Button variant={ask?.danger ? "destructive" : "default"} onClick={() => close(true)}>
                {ask?.action}
              </Button>
            </div>
          </A.Content>
        </A.Portal>
      </A.Root>
    </ConfirmContext.Provider>
  );
}
