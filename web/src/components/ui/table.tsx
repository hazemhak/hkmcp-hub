import type * as React from "react";
import { cn } from "@/lib/utils";

export function Table({ className, ...props }: React.ComponentProps<"table">) {
  return (
    <div className="overflow-x-auto">
      <table className={cn("w-full text-sm", className)} {...props} />
    </div>
  );
}
export const Th = ({ className, ...props }: React.ComponentProps<"th">) => <th scope="col" className={cn("px-4 py-2.5 text-start text-xs font-medium whitespace-nowrap text-muted-foreground", className)} {...props} />;
export const Td = ({ className, ...props }: React.ComponentProps<"td">) => <td className={cn("border-t px-4 py-2.5 align-middle", className)} {...props} />;
