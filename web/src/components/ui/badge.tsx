import type * as React from "react";
import { cn } from "@/lib/utils";

const tones = {
  neutral: "bg-muted text-muted-foreground",
  accent: "bg-accent text-accent-foreground",
  good: "bg-[var(--good-mark)]/12 text-good",
  warning: "bg-[var(--warning-mark)]/18 text-warning",
  bad: "bg-[var(--critical-mark)]/12 text-destructive",
};
export function Badge({ tone = "neutral", className, ...props }: React.ComponentProps<"span"> & { tone?: keyof typeof tones }) {
  return <span className={cn("inline-flex w-fit items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium whitespace-nowrap [&_svg]:size-3", tones[tone], className)} {...props} />;
}
