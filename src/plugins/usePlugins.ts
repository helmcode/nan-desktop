// The plugins installed in the app, kept up to date.

import { listPlugins } from "./api";
import type { Listed } from "./types";
import { useFresh, type Fresh } from "./useFresh";

export function usePlugins(): Fresh<Listed> {
  return useFresh(listPlugins);
}
