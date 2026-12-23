import { encode } from "uqr";
import { backend, run } from "./backend";
import { h } from "./dom";
import { isMacPlatform } from "./state";
import type { PhoneRequest, PhoneState } from "./types";

interface PanelHooks {
  /** Where the panel is now, or null once it closed. Web pages make room for it. */
  placed: (panel: DOMRect | null) => void;
  opened: () => void;
  closed: () => void;
}

/** The first phone that asks to be let in and was not put off yet. */
export function openRequest(phone: PhoneState | null, putOff: ReadonlySet<string>): PhoneRequest | null {
  return phone?.requests.find((r) => !putOff.has(r.id)) ?? null;
}

/** A connected laptop is nothing special, because laptops stay connected. */
export function phoneStatus(phone: PhoneState | null): "connected" | "on" | "off" {
  if (phone?.devices.some((d) => d.connected && !d.laptop)) return "connected";
  return phone?.enabled ? "on" : "off";
}

/** Opens beside the sidebar: the page for the phone, who may use it, and whether this
 * computer stays awake. Opens by itself when a phone asks to be let in. */
export class PhonePanel {
  public readonly element = h("div", { class: "phone-panel", role: "dialog", "aria-label": "Phone and laptops", hidden: true });
  private phone: PhoneState | null = null;
  /** Requests the user closed the panel on. */
  private readonly putOff = new Set<string>();
  /** The request that opened the panel. It closes again after the answer. */
  private openedFor: string | null = null;
  private adding = false;
  private copied = false;
  private drawn = "";

  constructor(
    root: HTMLElement,
    private readonly button: HTMLElement,
    private readonly hooks: PanelHooks,
  ) {
    root.appendChild(this.element);
    button.addEventListener("click", () => (this.isOpen ? this.close() : this.open()));
    // Leaves the keyboard where it is, so nobody types into the panel by accident.
    for (const element of [this.element, button]) element.addEventListener("mousedown", (ev) => ev.preventDefault());
    document.addEventListener("mousedown", (ev) => {
      const at = ev.target as Node;
      if (this.isOpen && !this.element.contains(at) && !button.contains(at)) this.close();
    });
    window.addEventListener("resize", () => this.place());
  }

  public get isOpen(): boolean {
    return !this.element.hidden;
  }

  public update(phone: PhoneState | null): void {
    this.phone = phone;
    this.button.hidden = !phone;
    this.button.dataset.phone = phoneStatus(phone);
    this.button.dataset.mark = phone?.requests.length ? "needs" : "";

    const request = openRequest(phone, this.putOff);
    if (!this.isOpen && request) {
      this.openedFor = request.id;
      this.open();
    } else if (this.openedFor && !request) {
      this.close();
    }
    if (!phone && this.isOpen) this.close();
    this.draw();
  }

  private open(): void {
    this.element.hidden = false;
    this.hooks.opened();
    this.draw();
  }

  private close(): void {
    for (const request of this.phone?.requests ?? []) this.putOff.add(request.id);
    this.openedFor = null;
    this.adding = false;
    this.element.hidden = true;
    this.hooks.placed(null);
    this.hooks.closed();
  }

  private draw(): void {
    const phone = this.phone;
    if (!phone || !this.isOpen) return;
    // Replacing a button while it is pressed would lose the click.
    const key = JSON.stringify([phone, this.adding, this.copied]);
    if (key !== this.drawn || !this.element.firstChild) {
      this.drawn = key;
      this.element.replaceChildren(
        h("header", {}, h("b", {}, "Phone and laptops"), this.act("×", "phone-close", () => this.close(), "Close")),
        ...phone.requests.map((request) => this.request(request)),
        this.toggle("Use tabmux from your other devices", phone.enabled, (enabled) => backend.setPhone({ enabled })),
        ...this.page(phone),
        ...(phone.devices.length > 0 ? [this.devices(phone)] : []),
        this.toggle("Stay awake while agents work", phone.keep_awake, (keepAwake) => backend.setPhone({ keepAwake })),
        h("p", {}, isMacPlatform()
          ? "Until 30 minutes after they finish. Leave the lid open, a Mac always sleeps when it is closed."
          : "Until 30 minutes after they finish, even with the lid closed. Switch it off before you pack the laptop."),
      );
    }
    this.place();
  }

  private request(request: PhoneRequest): HTMLElement {
    const answer = (allow: boolean) => run(backend.answerPhone(request.id, allow));
    return h("section", { class: "phone-request" },
      request.laptop
        ? h("p", {}, h("b", {}, request.name), ` wants to connect. You can then use the terminals of each laptop on the other. Allow it only if ${request.name} shows this number:`)
        : h("p", {}, h("b", {}, request.name), " wants to use your terminals. Allow it only if it shows this number:"),
      h("strong", {}, request.code),
      h("div", {}, this.act("Refuse", "phone-btn", () => answer(false)), this.act("Allow", "phone-btn main", () => answer(true))),
    );
  }

  private page(phone: PhoneState): Node[] {
    if (!phone.enabled) {
      return [h("p", {}, "Opens a page with your terminals for the phone's browser, and lets your other laptops find this one. Only devices signed in to your own Tailscale can reach it, and each new one has to be allowed here.")];
    }
    if (phone.problem) return [h("p", { class: "phone-problem" }, phone.problem), ...this.fix(phone)];
    const [address, other] = phone.addresses;
    if (!address) return [h("p", {}, "Starting…")];
    const nodes: Node[] = [];
    // Whoever asks has already found the page.
    if (phone.requests.length === 0 && (phone.devices.every((d) => d.laptop) || this.adding)) {
      nodes.push(qrCode(address), h("p", {}, "Scan this with your phone. Tailscale has to be on there too, with the same account."));
    }
    nodes.push(this.act(this.copied ? "Copied" : address, "phone-address", () => this.copy(address), "Copy the address"));
    if (other && this.adding) nodes.push(h("p", {}, `If that does not open: ${other}`));
    return nodes;
  }

  private fix({ fix }: PhoneState): Node[] {
    if (!fix) return [];
    if ("open" in fix) {
      return [this.act("Get Tailscale", "phone-address", () => run(backend.openExternalUrl(fix.open)), fix.open),
        h("p", {}, "Install it here and on your phone, and sign in to the same account on both.")];
    }
    return [this.act(this.copied ? "Copied" : fix.run, "phone-address command", () => this.copy(fix.run), "Copy the command"),
      h("p", {}, "Run this in a terminal tab. The page starts by itself a few seconds later.")];
  }

  private devices(phone: PhoneState): HTMLElement {
    const list = h("section", { class: "phone-devices" });
    for (const device of phone.devices) {
      list.append(h("div", {},
        h("i", { class: device.connected ? "on" : "", title: device.connected ? "Connected" : "Not connected" }),
        h("span", {}, device.name, device.laptop && h("small", {}, "laptop")),
        this.act("Remove", "phone-link", () => run(backend.forgetPhone(device.id))),
      ));
    }
    if (phone.enabled && phone.addresses.length > 0) {
      const hasPhone = phone.devices.some((d) => !d.laptop);
      list.append(...(hasPhone ? [this.act(this.adding ? "Hide the code" : "Add another phone", "phone-link add", () => {
        this.adding = !this.adding;
        this.draw();
      })] : []), h("p", {}, "Your other laptops show up in the sidebar, and on the same page, once you switch this on there too."));
    }
    return list;
  }

  private copy(text: string): void {
    void backend.writeClipboard(text);
    this.copied = true;
    this.draw();
    window.setTimeout(() => {
      this.copied = false;
      this.draw();
    }, 1500);
  }

  private act(text: string, className: string, action: () => void, label?: string): HTMLButtonElement {
    const button = h("button", { class: className, title: label ?? false, "aria-label": label && text.length < 2 ? label : false }, text);
    button.addEventListener("click", action);
    return button;
  }

  private toggle(text: string, on: boolean, change: (on: boolean) => Promise<void>): HTMLElement {
    const button = h("button", { class: "phone-switch", role: "switch", "aria-checked": String(on) }, h("span", {}, text), h("i", {}));
    button.addEventListener("click", () => run(change(!on)));
    return button;
  }

  /** Call after the sidebar changed. */
  public place(): void {
    if (!this.isOpen) return;
    const sidebar = this.button.closest(".sidebar")?.getBoundingClientRect();
    this.element.style.left = `${Math.round((sidebar?.right ?? 0) + 4)}px`;
    this.hooks.placed(this.element.getBoundingClientRect());
  }
}

function qrCode(text: string): HTMLElement {
  const { data, size } = encode(text, { border: 0, ecc: "M" });
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  const squares = data.flatMap((row, y) => row.flatMap((dark, x) => (dark ? [`M${x} ${y}h1v1h-1z`] : [])));
  path.setAttribute("d", squares.join(""));
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  // Scanners need the light space around it.
  svg.setAttribute("viewBox", `-3 -3 ${size + 6} ${size + 6}`);
  svg.setAttribute("shape-rendering", "crispEdges");
  svg.append(path);
  const code = h("div", { class: "phone-code", role: "img", "aria-label": `QR code for ${text}` });
  code.append(svg);
  return code;
}
