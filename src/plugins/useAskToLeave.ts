import { useContext, useLayoutEffect } from "react";
import { LeaveGuardContext, type Ask } from "./leaveGuard";

/** Leaves the screen as it is: work is under way. */
export const stay: Ask = () => undefined;

/** While `ask` is not null, leaving the screen goes through it. */
export function useAskToLeave(ask: Ask | null): void {
  const guard = useContext(LeaveGuardContext);
  // Before the browser paints: a click as soon as the screen shows is asked too.
  useLayoutEffect(() => {
    guard.set(ask);
    return () => guard.set(null);
  }, [guard, ask]);
}
