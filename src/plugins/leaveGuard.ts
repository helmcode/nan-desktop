// Asks before leaving a screen with unsaved work. The screen sets what
// asks; whoever changes the screen goes through `leave`.

import { createContext } from "react";

export type Ask = (go: () => void) => void;

export interface LeaveGuard {
  /** Run `go` now, or once the user agrees to lose the work. */
  leave: (go: () => void) => void;
  set: (ask: Ask | null) => void;
}

export function leaveGuard(): LeaveGuard {
  let ask: Ask | null = null;
  return {
    leave: (go) => (ask ? ask(go) : go()),
    set: (next) => {
      ask = next;
    },
  };
}

export const LeaveGuardContext = createContext<LeaveGuard>(leaveGuard());
