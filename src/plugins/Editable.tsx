// The controls inside work only while they are not `disabled`.

import type { ReactNode } from "react";

export function Editable({ disabled, children }: { disabled: boolean; children: ReactNode }) {
  return (
    <fieldset className="plugin-editable" role="presentation" disabled={disabled}>
      {children}
    </fieldset>
  );
}
