// A PermissionLevelState for component tests.
import { vi } from "vitest";
import type { PermissionLevel } from "../permissions/api";
import type { PermissionLevelState } from "../permissions/usePermissionLevel";

export function stubPermission(
  level: PermissionLevel | null = "automatic",
  overrides: Partial<PermissionLevelState> = {},
): PermissionLevelState {
  return {
    level,
    busy: false,
    failed: false,
    loadFailed: false,
    choose: vi.fn(async () => true),
    clearFailed: vi.fn(),
    reload: vi.fn(),
    ...overrides,
  };
}
