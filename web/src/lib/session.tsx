import { createContext, useContext } from "react";
import type { AuthState, Role, User } from "./api";

const rank: Record<Role, number> = { viewer: 0, operator: 1, admin: 2 };
export const SessionContext = createContext<AuthState | null>(null);
export function useSession() {
  const s = useContext(SessionContext)!;
  const user = s.user as User;
  return { ...s, user, can: (role: Role) => rank[user.role] >= rank[role] };
}
