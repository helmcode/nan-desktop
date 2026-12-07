// @vitest-environment jsdom
// The "Intelligence level" button in the composer and its slider: fastest
// models on the left, smartest on the right, the level on top and the model
// name in small print under the slider.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { I18nProvider, type Lang } from "../i18n";
import { IntelligencePicker } from "./IntelligencePicker";

const MODELS = ["deepseek-v4-flash", "glm5.3", "glm5.3-flash"];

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

afterEach(() => cleanup());

describe("IntelligencePicker", () => {
  it("is a closed button until clicked", () => {
    renderPicker();
    expect(button().getAttribute("aria-expanded")).toBe("false");
    expect(button().textContent).toContain("Intelligence level");
    expect(screen.queryByRole("slider")).toBeNull();
  });

  it("opens a slider at the current model, with its level above and its name below", () => {
    renderPicker();
    fireEvent.click(button());
    expect(button().getAttribute("aria-expanded")).toBe("true");
    const s = slider() as HTMLInputElement;
    expect(document.activeElement).toBe(s);
    expect(s.min).toBe("0");
    expect(s.max).toBe("2");
    expect(s.value).toBe("1");
    expect(s.getAttribute("aria-valuetext")).toBe("Medium, deepseek-v4-flash");
    const panel = screen.getByRole("dialog", { name: "Intelligence level" });
    expect(panel.querySelector(".intelligence-level")?.textContent).toBe("Medium");
    expect(panel.querySelector(".intelligence-model")?.textContent).toBe("deepseek-v4-flash");
  });

  it("moving right picks a smarter model, moving left a faster one", () => {
    const { onChange } = renderPicker();
    fireEvent.click(button());
    fireEvent.change(slider(), { target: { value: "2" } });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3");
    expect(screen.getByText("High")).toBeTruthy();
    expect(screen.getByText("glm5.3")).toBeTruthy();
    fireEvent.change(slider(), { target: { value: "0" } });
    expect(onChange).toHaveBeenLastCalledWith("glm5.3-flash");
    expect(screen.getByText("Low")).toBeTruthy();
    expect(slider().getAttribute("aria-valuetext")).toBe("Low, glm5.3-flash");
  });

  it("labels the slider's ends as faster and smarter", () => {
    renderPicker();
    fireEvent.click(button());
    const panel = screen.getByRole("dialog", { name: "Intelligence level" });
    expect(panel.textContent).toContain("Faster");
    expect(panel.textContent).toContain("Smarter");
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
    fireEvent.change(s, { target: { value: "2" } });
    expect(screen.getByText("Alta")).toBeTruthy();
    const panel = screen.getByRole("dialog", { name: "Nivel de inteligencia" });
    expect(panel.textContent).toContain("Más rápido");
    expect(panel.textContent).toContain("Más inteligente");
  });
});
