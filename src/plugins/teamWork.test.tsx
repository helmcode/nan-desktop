// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useTeamWork, workOn } from "./teamWork";

it("lets one change at a time through for each plugin, and tells every screen", async () => {
  const screens = [renderHook(() => useTeamWork()), renderHook(() => useTeamWork())];
  let end = (): void => undefined;
  const first = act(() => workOn("t1", () => new Promise<string>((resolve) => (end = () => resolve("done")))));
  await act(async () => undefined);
  for (const { result } of screens) expect([...result.current.working]).toEqual(["t1"]);
  const refused = vi.fn();
  expect(await workOn("t1", refused)).toBeNull();
  expect(refused).not.toHaveBeenCalled();
  await act(async () => expect(await workOn("t2", async () => "other")).toBe("other"));
  end();
  expect(await first).toBe("done");
  await act(async () => {
    await expect(workOn("t1", () => Promise.reject(new Error("no")))).rejects.toThrow("no");
  });
  for (const { result } of screens) expect(result.current.working.size).toBe(0);
});
