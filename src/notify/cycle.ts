// "Once per session" guard for the notify modal cycle (spec REQ-9). A
// session is one sign-in of one account in this app run, keyed by the realm
// (the opaque per-user hash), so a different account gets its own cycle.
// The guard lives in memory: it survives the chat shell remounting, and the
// next app launch is a new session. sessionStorage backs it up across a
// reload of the webview; every access is wrapped, so a blocked storage only
// loses that reload guard.

type CycleState = "running" | "done";

const memory = new Map<string, CycleState>();

export const notifyCycleStorageKey = (userKey: string): string => `nan.notify.cycle.${userKey}`;

/** True when the caller owns this user's cycle and must run it. */
export function claimNotifyCycle(userKey: string): boolean {
  if (memory.has(userKey)) return false;
  try {
    if (window.sessionStorage.getItem(notifyCycleStorageKey(userKey))) {
      memory.set(userKey, "done");
      return false;
    }
  } catch {
    // Storage unavailable: the memory guard still holds.
  }
  memory.set(userKey, "running");
  return true;
}

/** The cycle ended. `persist` also records it for a reload; a transient
 *  failure does not, so a reload can try again. */
export function finishNotifyCycle(userKey: string, persist: boolean): void {
  memory.set(userKey, "done");
  if (!persist) return;
  try {
    window.sessionStorage.setItem(notifyCycleStorageKey(userKey), "1");
  } catch {
    // Storage unavailable: only the reload guard is lost.
  }
}

/** The owner unmounted before the cycle ended: the next mount resumes it. */
export function releaseNotifyCycle(userKey: string): void {
  if (memory.get(userKey) === "running") memory.delete(userKey);
}

/** The sign-in ended (sign-out, or the session found gone): the next
 *  sign-in in this app run owns a new cycle. Drops every account's guard,
 *  in memory and in sessionStorage; a blocked storage keeps only the reload
 *  guard. */
export function clearNotifyCycle(): void {
  memory.clear();
  try {
    const prefix = notifyCycleStorageKey("");
    const keys: string[] = [];
    for (let i = 0; i < window.sessionStorage.length; i++) {
      const key = window.sessionStorage.key(i);
      if (key?.startsWith(prefix)) keys.push(key);
    }
    for (const key of keys) window.sessionStorage.removeItem(key);
  } catch {
    // Storage unavailable: nothing persisted to clear.
  }
}

/** Tests only: a reload of the webview (the memory guard dies with it). */
export function resetNotifyCycleMemory(): void {
  memory.clear();
}

/** Tests only: a fresh app run (memory and the reload guard). */
export function resetNotifyCycleForTests(): void {
  memory.clear();
  try {
    window.sessionStorage.clear();
  } catch {
    // Nothing persisted.
  }
}
