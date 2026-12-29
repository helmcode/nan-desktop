// shadcn/ui Select with desktop icons and theme tokens.
import { useState, type ComponentProps } from "react";
import * as SelectPrimitive from "@radix-ui/react-select";
import { IconCheck, IconChevronDown } from "../../icons";
import { useEscapeLayer } from "../../escapeLayers";
import "./select.css";

export function Select(props: ComponentProps<typeof SelectPrimitive.Root>) {
  const [open, setOpen] = useState(false);
  useEscapeLayer(open);
  return <SelectPrimitive.Root {...props} open={open} onOpenChange={setOpen} />;
}
export const SelectValue = SelectPrimitive.Value;

export function SelectTrigger({ children, ...props }: ComponentProps<typeof SelectPrimitive.Trigger>) {
  return <SelectPrimitive.Trigger data-slot="select-trigger" className="ui-select" {...props}>
    {children}
    <SelectPrimitive.Icon asChild><IconChevronDown size={16} /></SelectPrimitive.Icon>
  </SelectPrimitive.Trigger>;
}

export function SelectContent({ children }: ComponentProps<typeof SelectPrimitive.Content>) {
  return <SelectPrimitive.Portal>
    <SelectPrimitive.Content data-slot="select-content" className="ui-options" position="popper"
      sideOffset={5} collisionPadding={12}>
      <SelectPrimitive.Viewport>{children}</SelectPrimitive.Viewport>
    </SelectPrimitive.Content>
  </SelectPrimitive.Portal>;
}

export function SelectItem({ children, ...props }: ComponentProps<typeof SelectPrimitive.Item>) {
  return <SelectPrimitive.Item data-slot="select-item" {...props}>
    <SelectPrimitive.ItemText>{children}</SelectPrimitive.ItemText>
    <SelectPrimitive.ItemIndicator><IconCheck size={16} /></SelectPrimitive.ItemIndicator>
  </SelectPrimitive.Item>;
}
