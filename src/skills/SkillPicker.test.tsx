// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { SkillPicker } from "./SkillPicker";

afterEach(cleanup);

it("offers a way to get a first skill when there is none", () => {
  const onCreate = vi.fn();
  render(<I18nProvider initial="es">
    <SkillPicker items={[]} activeIndex={0} hasSkills={false} onPick={vi.fn()} onCreate={onCreate} createLabel="Crear un plugin" />
  </I18nProvider>);
  fireEvent.click(screen.getByRole("button", { name: "Crear un plugin" }));
  expect(onCreate).toHaveBeenCalledOnce();
});
