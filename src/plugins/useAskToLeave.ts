import { useContext, useEffect } from "react";
import { LeaveGuardContext, type Ask } from "./leaveGuard";

/** Leaves the screen as it is: work is under way. */
export const stay: Ask = () => undefined;

/** While `ask` is not null, leaving the screen goes through it. */
export function useAskToLeave(ask: Ask | null): void {
  const guard = useContext(LeaveGuardContext);
  useEffect(() => {
    guard.set(ask);
    return () => guard.set(null);
  }, [guard, ask]);
}
