// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { I18nProvider } from "../i18n";
import { emit, invokedWith, resetTauri } from "../test/tauriMock";
import { FeedbackModal } from "./FeedbackModal";
import { EMPTY_DRAFT, FEEDBACK_DROPPED_EVENT, MAX_SHOTS, type FeedbackDraft } from "./feedback";

const PNG_BYTES = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0]);

function png(name = "shot.png"): File {
  return new File([PNG_BYTES], name, { type: "image/png" });
}

function pasteFiles(target: Element, files: File[]): void {
  const items = files.map((file) => ({ kind: "file", getAsFile: () => file }));
  fireEvent.paste(target, { clipboardData: { items, files, getData: () => "" } });
}

let sendImpl: (args: Record<string, unknown> | undefined) => unknown;

beforeEach(() => {
  sendImpl = () => null;
  resetTauri({
    feedback_send: (args) => sendImpl(args),
    feedback_set_accepting: () => undefined,
  });
});

afterEach(() => {
  cleanup();
});

function renderModal(draft: FeedbackDraft = EMPTY_DRAFT) {
  const onClose = vi.fn();
  const onSent = vi.fn();
  const onDraftChange = vi.fn();
  render(
    <I18nProvider initial="en">
      <FeedbackModal draft={draft} onDraftChange={onDraftChange} page="/chat" onClose={onClose} onSent={onSent} />
    </I18nProvider>,
  );
  return { onClose, onSent, onDraftChange, dialog: screen.getByRole("dialog", { name: "Send feedback" }) };
}

function fill(type = "bug", message = "The export button does nothing.") {
  fireEvent.change(screen.getByRole("combobox", { name: "Type" }), { target: { value: type } });
  fireEvent.change(screen.getByRole("textbox", { name: /Message/ }), { target: { value: message } });
}

describe("FeedbackModal", () => {
  it("opens with the type focused and takes window drops while open", async () => {
    renderModal();
    expect(document.activeElement).toBe(screen.getByRole("combobox", { name: "Type" }));
    await waitFor(() => expect(invokedWith("feedback_set_accepting")).toEqual([{ accepting: true }]));
    cleanup();
    expect(invokedWith("feedback_set_accepting").at(-1)).toEqual({ accepting: false });
  });

  it("requires a type and a message before sending", async () => {
    renderModal();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByText("Choose a type.")).toBeTruthy();
    expect(invokedWith("feedback_send")).toEqual([]);

    fireEvent.change(screen.getByRole("combobox", { name: "Type" }), { target: { value: "feature" } });
    fireEvent.change(screen.getByRole("textbox", { name: /Message/ }), { target: { value: "   " } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByText("Write a message.")).toBeTruthy();
    expect(invokedWith("feedback_send")).toEqual([]);
  });

  it("refuses a message over 4000 characters", async () => {
    renderModal();
    fill("bug", "a".repeat(4001));
    expect(screen.getByText("4001 / 4000")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByText("4000 characters or fewer.")).toBeTruthy();
    expect(invokedWith("feedback_send")).toEqual([]);
  });

  it("sends type, message, page and screenshots and reports success", async () => {
    const { onSent, dialog } = renderModal();
    fill();
    pasteFiles(dialog, [png()]);
    expect(await screen.findByRole("img", { name: "Screenshot 1" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(onSent).toHaveBeenCalledTimes(1));
    expect(onSent).toHaveBeenCalledWith();
    const [args] = invokedWith("feedback_send");
    const draft = (args as { draft: Record<string, unknown> }).draft;
    expect(draft.type).toBe("bug");
    expect(draft.message).toBe("The export button does nothing.");
    expect(draft.page).toBe("/chat");
    expect(draft.attachments).toEqual([btoa(String.fromCharCode(...PNG_BYTES))]);
    // Only the user's own input crosses: no reporter, key, URL or content.
    expect(Object.keys(draft).sort()).toEqual(["attachments", "message", "page", "type"]);
  });

  it("lets people inspect the full screenshot and remove it before sending", async () => {
    const { dialog } = renderModal();
    pasteFiles(dialog, [png()]);
    const review = await screen.findByRole("button", { name: "Review screenshot 1" });
    fireEvent.click(review);
    expect(review.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Remove screenshot 1" }));
    expect(screen.queryByRole("img")).toBeNull();
    expect(invokedWith("feedback_send")).toHaveLength(0);
  });

  it("blocks the 6th screenshot with an inline message", async () => {
    const { dialog } = renderModal();
    pasteFiles(dialog, Array.from({ length: MAX_SHOTS }, (_, i) => png(`${i}.png`)));
    await waitFor(() => expect(screen.getAllByRole("img")).toHaveLength(MAX_SHOTS));
    expect(screen.queryByTestId("feedback-shot-problem")).toBeNull();

    pasteFiles(dialog, [png("sixth.png")]);
    expect((await screen.findByTestId("feedback-shot-problem")).textContent).toBe("You can add up to 5 screenshots.");
    expect(screen.getAllByRole("img")).toHaveLength(MAX_SHOTS);

    // A drop that would overflow is blocked the same way.
    act(() => emit(FEEDBACK_DROPPED_EVENT, { images: [{ mime: "image/png", data_base64: "iVBORw0KGgo=" }], rejected: [] }));
    expect(screen.getAllByRole("img")).toHaveLength(MAX_SHOTS);

    // Removing one makes room again.
    fireEvent.click(screen.getByRole("button", { name: "Remove screenshot 1" }));
    expect(screen.getAllByRole("img")).toHaveLength(MAX_SHOTS - 1);
    expect(screen.queryByTestId("feedback-shot-problem")).toBeNull();
  });

  it("a paste of 6 at once keeps 5 and says why", async () => {
    const { dialog } = renderModal();
    pasteFiles(dialog, Array.from({ length: MAX_SHOTS + 1 }, (_, i) => png(`${i}.png`)));
    expect((await screen.findByTestId("feedback-shot-problem")).textContent).toBe("You can add up to 5 screenshots.");
    expect(screen.getAllByRole("img")).toHaveLength(MAX_SHOTS);
  });

  it("refuses non-image and oversized files", async () => {
    const { dialog } = renderModal();
    pasteFiles(dialog, [new File(["x"], "a.gif", { type: "image/gif" })]);
    expect((await screen.findByTestId("feedback-shot-problem")).textContent).toBe(
      "Only PNG, JPEG or WebP images can be added.",
    );
    const big = new File([new Uint8Array(5 * 1024 * 1024 + 1)], "big.png", { type: "image/png" });
    pasteFiles(dialog, [big]);
    await waitFor(() =>
      expect(screen.getByTestId("feedback-shot-problem").textContent).toBe("That image is larger than 5 MB."),
    );
    expect(screen.queryAllByRole("img")).toHaveLength(0);
  });

  it("takes screenshots dropped on the window (read by the core)", async () => {
    renderModal();
    await waitFor(() => expect(invokedWith("feedback_set_accepting")).toHaveLength(1));
    act(() =>
      emit(FEEDBACK_DROPPED_EVENT, {
        images: [{ mime: "image/png", data_base64: "iVBORw0KGgo=" }],
        rejected: ["unsupported_image"],
      }),
    );
    expect(screen.getAllByRole("img")).toHaveLength(1);
    expect(screen.getByTestId("feedback-shot-problem").textContent).toBe("Only PNG, JPEG or WebP images can be added.");
  });

  it("on 429 shows the localized limit message and offers no retry button", async () => {
    sendImpl = () => {
      throw { kind: "rate_limited" };
    };
    const { onSent, onClose } = renderModal();
    fill();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const error = await screen.findByTestId("feedback-error");
    expect(error.textContent).toBe("You have sent a lot of feedback recently. Try again later.");
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Send" })));
    expect(screen.queryByRole("button", { name: /retry|try again/i })).toBeNull();
    expect(onSent).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("shows a clear message for other errors and keeps the draft", async () => {
    sendImpl = () => {
      throw { kind: "network" };
    };
    const { onSent } = renderModal();
    fill();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect((await screen.findByTestId("feedback-error")).textContent).toBe(
      "No connection. Your draft is kept; check your internet and send again.",
    );
    expect(onSent).not.toHaveBeenCalled();
    expect((screen.getByRole("textbox", { name: /Message/ }) as HTMLTextAreaElement).value).toBe(
      "The export button does nothing.",
    );
    // Server text is never shown, even if something passed it along.
    sendImpl = () => {
      throw { kind: "server", message: "internal stack trace" };
    };
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() =>
      expect(screen.getByTestId("feedback-error").textContent).toBe(
        "We could not send your feedback. Your draft is kept; try again later.",
      ),
    );
  });

  it("keeps the draft for the app and restores it on reopen", async () => {
    const { onDraftChange } = renderModal();
    fill("docs", "Typo in the setup guide.");
    expect(onDraftChange).toHaveBeenLastCalledWith({ type: "docs", message: "Typo in the setup guide.", shots: [] });
    cleanup();
    renderModal({ type: "docs", message: "Typo in the setup guide.", shots: [] });
    expect((screen.getByRole("textbox", { name: /Message/ }) as HTMLTextAreaElement).value).toBe("Typo in the setup guide.");
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: /Message/ }));
  });

  it("keeps focus when a screenshot is removed as soon as the pasted shots appear", async () => {
    const { dialog, onDraftChange } = renderModal();
    // Act at the first commit, while the effects for the paste are still running.
    onDraftChange.mockImplementation(({ shots }: FeedbackDraft) => {
      if (shots.length === 3) screen.getByRole("button", { name: "Remove screenshot 2" }).click();
    });
    pasteFiles(dialog, [png("a.png"), png("b.png"), png("c.png")]);
    await waitFor(() => expect(screen.getAllByRole("img")).toHaveLength(2));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove screenshot 2" }));
  });

  it("removing a screenshot by keyboard moves focus to the next remove button, then to Add screenshot", async () => {
    const { dialog } = renderModal();
    pasteFiles(dialog, [png("a.png"), png("b.png"), png("c.png")]);
    await waitFor(() => expect(screen.getAllByRole("img")).toHaveLength(3));
    // Remove the middle one: focus goes to the one that took its place.
    fireEvent.click(screen.getByRole("button", { name: "Remove screenshot 2" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove screenshot 2" })));
    // Remove the last: focus goes to the previous one.
    fireEvent.click(screen.getByRole("button", { name: "Remove screenshot 2" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove screenshot 1" })));
    // Remove the only one left: focus goes to Add screenshot.
    fireEvent.click(screen.getByRole("button", { name: "Remove screenshot 1" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /Add screenshot/ })));
  });

  it("Escape and a click on the backdrop do not close it while sending", async () => {
    let release: () => void = () => undefined;
    sendImpl = () => new Promise<void>((resolve) => (release = resolve));
    const { onClose, onSent, dialog } = renderModal();
    fill();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await screen.findByRole("button", { name: "Sending…" });
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.mouseDown(dialog.parentElement as HTMLElement);
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => release());
    expect(onSent).toHaveBeenCalledTimes(1);
  });

  it("Escape and Cancel close the modal", () => {
    const { onClose } = renderModal();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("renders in Spanish", () => {
    render(
      <I18nProvider initial="es">
        <FeedbackModal draft={EMPTY_DRAFT} onDraftChange={() => undefined} page="/chat" onClose={() => undefined} onSent={() => undefined} />
      </I18nProvider>,
    );
    expect(screen.getByRole("dialog", { name: "Enviar comentarios" })).toBeTruthy();
  });
});
