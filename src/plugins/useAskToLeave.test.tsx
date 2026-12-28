// @vitest-environment jsdom
import { useContext, useLayoutEffect } from "react";
import { cleanup, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { leaveGuard, LeaveGuardContext } from "./leaveGuard";
import { useAskToLeave } from "./useAskToLeave";

afterEach(cleanup);

it("asks from the moment the screen is shown", () => {
  const ask = vi.fn();
  const go = vi.fn();
  function Screen() {
    useAskToLeave(ask);
    return null;
  }
  // Leaves in the same commit that shows the screen, before the browser
  // paints: a click can land right after that commit.
  function Shell() {
    const guard = useContext(LeaveGuardContext);
    useLayoutEffect(() => guard.leave(go), [guard]);
    return <Screen />;
  }
  render(
    <LeaveGuardContext.Provider value={leaveGuard()}>
      <Shell />
    </LeaveGuardContext.Provider>,
  );
  expect(ask).toHaveBeenCalledWith(go);
  expect(go).not.toHaveBeenCalled();
});
