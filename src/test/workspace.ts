// A workspace with no folders and inert actions, for the Settings tests
// that do not exercise the folders section.
import { vi } from "vitest";
import type { Workspace } from "../workspace";

export function emptyWorkspace(): Workspace {
  return {
    folders: [],
    computerWide: null,
    modes: {},
    busy: false,
    error: "",
    clearError: vi.fn(),
    refresh: vi.fn(async () => {}),
    addFolder: vi.fn(async () => true),
    pickFolder: vi.fn(async () => null),
    repickFolder: vi.fn(async () => true),
    setMode: vi.fn(async () => null),
    enableComputerWide: vi.fn(async () => true),
    disableComputerWide: vi.fn(async () => {}),
    removeGrant: vi.fn(async () => {}),
  };
}
