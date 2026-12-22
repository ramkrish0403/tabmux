import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu, type MenuOptions } from "@tauri-apps/api/menu";

export type MenuItems = NonNullable<MenuOptions["items"]>;

/** Shows a native menu, under `anchor` or at the mouse. Menus drawn by the
 * interface would be hidden behind web pages. */
export async function showMenu(items: MenuItems, anchor?: HTMLElement): Promise<void> {
  const menu = await Menu.new({ items });
  const box = anchor?.getBoundingClientRect();
  try {
    await menu.popup(box && new LogicalPosition(box.left, box.bottom + 2));
  } finally {
    await menu.close();
  }
}
