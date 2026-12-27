// @vitest-environment jsdom
// The confirmation shown before a chat is deleted for good.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { I18nProvider, type Lang } from "../i18n";
import { DeleteConversationDialog } from "./DeleteConversationDialog";

function renderDialog(lang: Lang = "en") {
  const onConfirm = vi.fn();
  const onCancel = vi.fn();
  render(
    <I18nProvider initial={lang}>
      <DeleteConversationDialog onConfirm={onConfirm} onCancel={onCancel} />
    </I18nProvider>,
  );
  return { onConfirm, onCancel };
}

afterEach(() => cleanup());

describe("DeleteConversationDialog", () => {
  it("asks with a title and says the deletion is permanent", () => {
    renderDialog();
    const dialog = screen.getByRole("alertdialog", { name: "Delete chat?" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(screen.getByText("This chat will be permanently deleted. This can't be undone.")).toBeTruthy();
    expect(dialog.getAttribute("aria-describedby")).toBe(screen.getByText(/permanently deleted/).id);
  });

  it("reads in Spanish", () => {
    renderDialog("es");
    expect(screen.getByRole("alertdialog", { name: "¿Eliminar la conversación?" })).toBeTruthy();
    expect(
      screen.getByText("Esta conversación se eliminará de forma permanente. Esto no se puede deshacer."),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cancelar" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Eliminar" })).toBeTruthy();
  });

  it("starts on Cancel, and Cancel cancels", () => {
    const { onConfirm, onCancel } = renderDialog();
    const cancel = screen.getByRole("button", { name: "Cancel" });
    expect(document.activeElement).toBe(cancel);
    fireEvent.click(cancel);
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onConfirm).not.toHaveBeenCalled();
  });

  it("Delete confirms", () => {
    const { onConfirm, onCancel } = renderDialog();
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("Escape and a click outside cancel; a click inside does not", () => {
    const { onCancel } = renderDialog();
    fireEvent.mouseDown(screen.getByRole("alertdialog"));
    expect(onCancel).not.toHaveBeenCalled();
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledTimes(1);
    const backdrop = screen.getByRole("alertdialog").parentElement;
    if (backdrop) fireEvent.mouseDown(backdrop);
    expect(onCancel).toHaveBeenCalledTimes(2);
  });
});
