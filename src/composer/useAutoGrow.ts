// Sizes a textarea to its content: one line when empty, taller as lines are
// added (the CSS max-height caps it and it scrolls beyond that).

import { useLayoutEffect, type RefObject } from "react";

export function useAutoGrow(ref: RefObject<HTMLTextAreaElement | null>, value: string): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [ref, value]);
}
