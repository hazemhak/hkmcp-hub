import { DropdownMenu as M } from "radix-ui";
import type * as React from "react";
import { cn } from "@/lib/utils";

export const Menu = M.Root;
export const MenuTrigger = M.Trigger;
export function MenuContent({ className, ...props }: React.ComponentProps<typeof M.Content>) {
  return (
    <M.Portal>
      <M.Content align="end" sideOffset={4} className={cn("z-50 min-w-48 rounded-lg border bg-popover p-1 shadow-lg", className)} {...props} />
    </M.Portal>
  );
}
export function MenuItem({ className, danger, ...props }: React.ComponentProps<typeof M.Item> & { danger?: boolean }) {
  return (
    <M.Item
      className={cn(
        "flex cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-sm outline-none data-[disabled]:pointer-events-none data-[disabled]:opacity-50 data-[highlighted]:bg-accent data-[highlighted]:text-accent-foreground [&_svg]:size-4 [&_svg]:shrink-0",
        danger && "text-destructive data-[highlighted]:text-destructive",
        className,
      )}
      {...props}
    />
  );
}
export const MenuLabel = (props: React.ComponentProps<typeof M.Label>) => <M.Label className="px-2.5 py-1.5 text-xs text-muted-foreground" {...props} />;
export const MenuSeparator = () => <M.Separator className="my-1 h-px bg-border" />;
