// Opens the composer's "+" menu, and picks one of its options by name;
// opens the composer's skill picker by typing "/".
import { fireEvent, screen, within } from "@testing-library/react";

export function openAddMenu(button = "Add files and more"): HTMLElement {
  fireEvent.click(screen.getByRole("button", { name: button }));
  return screen.getByRole("menu");
}

export function chooseFromAddMenu(name: string, button = "Add files and more"): void {
  const menu = openAddMenu(button);
  const item = within(menu).queryByRole("menuitem", { name }) ?? within(menu).getByRole("menuitemcheckbox", { name });
  fireEvent.click(item);
}

export function openSkillPicker(): void {
  fireEvent.change(screen.getByRole("textbox", { name: "Message" }), { target: { value: "/" } });
}
