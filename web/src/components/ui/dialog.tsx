import { X } from "lucide-react";
import { Dialog as D } from "radix-ui";
import type * as React from "react";
import { translate as t } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export const Dialog = D.Root;
export const DialogClose = D.Close;

const overlay = "fixed inset-0 z-50 bg-black/45 data-[state=open]:animate-in data-[state=open]:fade-in-0 data-[state=closed]:animate-out data-[state=closed]:fade-out-0";

function Shell({ title, description, footer, children }: { title: React.ReactNode; description?: React.ReactNode; footer?: React.ReactNode; children?: React.ReactNode }) {
  return (
    <>
      <div className="flex items-start gap-4 border-b px-5 py-4">
        <div className="min-w-0 flex-1 space-y-1">
          <D.Title className="text-base font-semibold break-words">{title}</D.Title>
          <D.Description className={cn("text-sm text-muted-foreground", !description && "sr-only")}>{description ?? title}</D.Description>
        </div>
        <D.Close className="-me-1.5 rounded-md p-1.5 text-muted-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring" aria-label={t("Close")}>
          <X className="size-4" />
        </D.Close>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">{children}</div>
      {footer && <div className="flex flex-wrap items-center justify-end gap-2 border-t px-5 py-3">{footer}</div>}
    </>
  );
}

type Props = Omit<React.ComponentProps<typeof D.Content>, "title"> & { title: React.ReactNode; description?: React.ReactNode; footer?: React.ReactNode };

export function DialogContent({ className, title, description, footer, children, ...props }: Props) {
  return (
    <D.Portal>
      <D.Overlay className={overlay} />
      <D.Content
        className={cn(
          "fixed start-1/2 top-1/2 z-50 flex max-h-[min(90dvh,52rem)] w-[calc(100vw-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col rounded-xl border bg-popover shadow-xl outline-none data-[state=open]:animate-in data-[state=open]:fade-in-0 data-[state=open]:zoom-in-97 rtl:translate-x-1/2",
          className,
        )}
        {...props}
      >
        <Shell title={title} description={description} footer={footer}>
          {children}
        </Shell>
      </D.Content>
    </D.Portal>
  );
}

/** A panel that slides in from the end side. */
export function SheetContent({ className, title, description, footer, children, ...props }: Props) {
  return (
    <D.Portal>
      <D.Overlay className={overlay} />
      <D.Content
        className={cn(
          "fixed inset-y-0 end-0 z-50 flex w-full max-w-2xl flex-col border-s bg-popover shadow-xl outline-none data-[state=open]:animate-in data-[state=open]:slide-in-from-right-12 data-[state=open]:fade-in-0 rtl:data-[state=open]:slide-in-from-left-12",
          className,
        )}
        {...props}
      >
        <Shell title={title} description={description} footer={footer}>
          {children}
        </Shell>
      </D.Content>
    </D.Portal>
  );
}
