// The question before an action that cannot be undone or that leaves work
// behind, over the whole window.

import type { ComponentProps } from "react";
import { createPortal } from "react-dom";
import { ConfirmDialog } from "../video/ConfirmDialog";

export function Confirm(props: ComponentProps<typeof ConfirmDialog>) {
  return createPortal(<ConfirmDialog {...props} />, document.body);
}
