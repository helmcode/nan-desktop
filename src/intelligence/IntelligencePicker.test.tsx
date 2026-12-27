// @vitest-environment jsdom
// The "Intelligence level" button in the composer and its slider: fastest
// models on the left, smartest on the right, the level on top and the model
// name in small print under the slider. The thumb follows the pointer while
// dragged and settles on the nearest model when released.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { I18nProvider, type Lang } from "../i18n";
import { IntelligencePicker } from "./IntelligencePicker";

const MODELS = ["glm5.3-flash", "deepseek-v4-flash", "glm5.3"];

function Harness({ onChange }: { onChange: (model: string) => void }) {
  const [model, setModel] = useState("deepseek-v4-flash");
  return (
    <>
      <button type="button">outside</button>
      <IntelligencePicker
        models={MODELS}
        value={model}
        onChange={(next) => {
          setModel(next);
          onChange(next);
        }}
      />
    </>
  );
}

function renderPicker(lang: Lang = "en") {
  const onChange = vi.fn();
  render(
    <I18nProvider initial={lang}>
      <Harness onChange={onChange} />
    </I18nProvider>,
  );
  return { onChange };
}

const button = () => screen.getByRole("button", { name: /Intelligence level/ });
const slider = () => screen.getByRole("slider", { name: "Intelligence level" });
const panel = () => screen.getByRole("dialog", { name: "Intelligence level" });
const position = () => Number(slider().style.getPropertyValue("--p"));

/** A 200px track starting at x = 100. */
function sizeTrack(): void {
  slider().getBoundingClientRect = () => ({ left: 100, top: 0, width: 200, height: 30 }) as DOMRect;
}

afterEach(() => cleanup());

describe("IntelligencePicker", () => {
  it("is a closed button showing the selected level; open, it reads Intelligence level", () => {
    renderPicker();
    expect(button().getAttribute("aria-expanded")).toBe("false");
    expect(button().textContent).toBe("Medium");
    expect(button().getAttribute("aria-label")).toBe("Intelligence level: Medium");
    expect(screen.queryByRole("slider")).toBeNull();
    fireEvent.click(button());
    expect(button().textContent).toBe("Intelligence level");
    fireEvent.keyDown(slider(), { key: "End" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(button().textContent).toBe("High");
  });

  it("opens a slider at the current model, with its level above and its name below", () => {
    renderPicker();
    fireEvent.click(button());
    expect(button().getAttribute("aria-expanded")).toBe("true");
    const s = slider();
    expect(document.activeElement).toBe(s);
    expect(s.getAttribute("aria-valuemin")).toBe("0");
    expect(s.getAttribute("aria-valuemax")).toBe("2");
    expect(s.getAttribute("aria-valuenow")).toBe("1");
    expect(s.getAttribute("aria-valuetext")).toBe("Medium, deepseek-v4-flash");
    expect(position()).toBe(0.5);
    expect(panel().querySelector(".intelligence-level")?.textContent).toBe("Medium");
    expect(panel().querySelector(".intelligence-model")?.textContent).toBe("deepseek-v4-flash");
    // The model name sits right under the level, above the slider.
    expect(panel().querySelector(".intelligence-level + .intelligence-model")).not.toBeNull();
    // One stop mark per model.
    expect(panel().querySelectorAll(".intelligence-stop")).toHaveLength(3);
  });

  it("follows the pointer while dragging and settles on the nearest model on release", () => {
    const { onChange } = renderPicker();
    fireEvent.click(button());
    sizeTrack();
    fireEvent.pointerDown(slider(), { clientX: 200, button: 0, pointerId: 1 });
    expect(slider().classList.contains("dragging")).toBe(true);
    fireEvent.pointerMove(slider(), { clientX: 270, pointerId: 1 });
    // Mid-drag the thumb sits under the pointer, not on a stop.
    expect(position()).toBeCloseTo(0.85);
    // The labels preview the model it would settle on; nothing is picked yet.
    expect(panel().querySelector(".intelligence-level")?.textContent).toBe("High");
    expect(panel().querySelector(".intelligence-model")?.textContent).toBe("glm5.3");
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.pointerUp(slider(), { clientX: 270, pointerId: 1 });
    expect(slider().classList.contains("dragging")).toBe(false);
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenLastCalledWith("glm5.3");
    expect(position()).toBe(1);
    expect(slider().getAttribute("aria-valuetext")).toBe("High, glm5.3");
  });

  it("a press on the track drags from there; releasing near the left picks the fastest", () => {
    const { onChange } = renderPicker();
    fireEvent.click(button());
    sizeTrack();
    fireEvent.pointerDown(slider(), { clientX: 130, button: 0, pointerId: 1 });
    expect(position()).toBeCloseTo(0.15);
    fireEvent.pointerUp(slider(), { clientX: 130, pointerId: 1 });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3-flash");
    expect(position()).toBe(0);
  });

  it("a cancelled drag settles too", () => {
    const { onChange } = renderPicker();
    fireEvent.click(button());
    sizeTrack();
    fireEvent.pointerDown(slider(), { clientX: 200, button: 0, pointerId: 1 });
    fireEvent.pointerMove(slider(), { clientX: 140, pointerId: 1 });
    fireEvent.pointerCancel(slider(), { pointerId: 1 });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3-flash");
    expect(slider().classList.contains("dragging")).toBe(false);
  });

  it("moves one stop per arrow key, and Home/End jump to the ends", () => {
    const { onChange } = renderPicker();
    fireEvent.click(button());
    fireEvent.keyDown(slider(), { key: "ArrowRight" });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3");
    fireEvent.keyDown(slider(), { key: "ArrowRight" });
    expect(onChange).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(slider(), { key: "Home" });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3-flash");
    fireEvent.keyDown(slider(), { key: "ArrowUp" });
    expect(onChange).toHaveBeenLastCalledWith("deepseek-v4-flash");
    fireEvent.keyDown(slider(), { key: "End" });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3");
    fireEvent.keyDown(slider(), { key: "ArrowLeft" });
    expect(slider().getAttribute("aria-valuetext")).toBe("Medium, deepseek-v4-flash");
  });

  it("labels the slider's ends as faster and smarter", () => {
    renderPicker();
    fireEvent.click(button());
    expect(panel().textContent).toContain("Faster");
    expect(panel().textContent).toContain("Smarter");
  });

  it("Escape closes it and gives focus back to the button", () => {
    renderPicker();
    fireEvent.click(button());
    fireEvent.keyDown(slider(), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(button());
  });

  it("a click outside closes it; a click inside does not", () => {
    renderPicker();
    fireEvent.click(button());
    fireEvent.mouseDown(slider());
    expect(screen.getByRole("dialog")).toBeTruthy();
    fireEvent.mouseDown(screen.getByRole("button", { name: "outside" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("speaks Spanish", () => {
    renderPicker("es");
    fireEvent.click(screen.getByRole("button", { name: /Nivel de inteligencia/ }));
    const s = screen.getByRole("slider", { name: "Nivel de inteligencia" });
    expect(s.getAttribute("aria-valuetext")).toBe("Media, deepseek-v4-flash");
    fireEvent.keyDown(s, { key: "End" });
    expect(screen.getByText("Alta")).toBeTruthy();
    const p = screen.getByRole("dialog", { name: "Nivel de inteligencia" });
    expect(p.textContent).toContain("Más rápido");
    expect(p.textContent).toContain("Más inteligente");
  });
});
