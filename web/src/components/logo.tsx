import { cn } from "@/lib/utils";

/** An H whose crossbar runs through one hub. */
export function Logo({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 32 32" className={cn("size-8 shrink-0", className)} aria-hidden>
      <rect width="32" height="32" rx="8" fill="#0b5c56" />
      <path d="M9 7.5v17M23 7.5v17M9 16h14" fill="none" stroke="#fff" strokeWidth="2.6" strokeLinecap="round" />
      <circle cx="16" cy="16" r="4.4" fill="var(--brand)" stroke="#0b5c56" strokeWidth="2" />
    </svg>
  );
}
