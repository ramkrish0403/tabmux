import { encode } from "uqr";
import { backend, run } from "./backend";
import { h, icon } from "./dom";
import { separator } from "./popup";
import { AWAKE_CHOICES, awakeText, type ComputerAwake } from "./stayAwake";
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

/** What the button says about them. */
export function devicesText(phone: PhoneState | null): string {
  if (phone?.requests.length) return `${phone.requests.length} ${phone.requests.length === 1 ? "asks" : "ask"}`;
  const connected = phone?.devices.filter((d) => d.connected).length ?? 0;
  if (connected > 0) return `${connected} connected`;
  return phone?.enabled ? "on" : "off";
}

/** Opens above its button: who may use this computer, the page for a new phone, and when
 * this computer and the connected ones stay awake. Opens by itself when a device asks to be let in. */
export class PhonePanel {
  public readonly element = h("div", { class: "pop devices", role: "dialog", "aria-label": "Devices", hidden: true });
  private phone: PhoneState | null = null;
  private computers: ComputerAwake[] = [];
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
    /** Where the button says how many are connected. */
    private readonly note: HTMLElement,
    private readonly hooks: PanelHooks,
  ) {
    root.appendChild(this.element);
    button.addEventListener("click", () => (this.isOpen ? this.close() : this.open()));
    // Leaves the keyboard where it is, so nobody types into the panel by accident.
    for (const element of [this.element, button]) element.addEventListener("mousedown", (ev) => ev.preventDefault());
    document.addEventListener("mousedown", (ev) => {
      const at = ev.target as Node;
      if (!this.element.contains(at) && !button.contains(at)) this.close();
    });
    window.addEventListener("keydown", (ev) => {
      if (ev.key !== "Escape" || !this.isOpen) return;
      ev.preventDefault();
      ev.stopPropagation();
      this.close();
    }, true);
    window.addEventListener("resize", () => this.place());
  }

  public get isOpen(): boolean {
    return !this.element.hidden;
  }

  public update(phone: PhoneState | null, computers: ComputerAwake[]): void {
    this.phone = phone;
    this.computers = computers;
    this.button.hidden = !phone;
    this.button.classList.toggle("asks", Boolean(phone?.requests.length));
    this.note.textContent = devicesText(phone);

    const request = openRequest(phone, this.putOff);
    if (!this.isOpen && request) {
      this.openedFor = request.id;
      this.open();
    } else if (this.openedFor && !request) {
      this.close();
    }
    if (!phone) this.close();
    this.draw();
  }

  public open(): void {
    this.hooks.opened();
    this.element.hidden = false;
    this.button.classList.add("open");
    this.draw();
  }

  public close(): void {
    if (!this.isOpen) return;
    for (const request of this.phone?.requests ?? []) this.putOff.add(request.id);
    this.openedFor = null;
    this.adding = false;
    this.element.hidden = true;
    this.button.classList.remove("open");
    this.hooks.placed(null);
    this.hooks.closed();
  }

  private draw(): void {
    const phone = this.phone;
    if (!phone || !this.isOpen) return;
    // Replacing a button while it is pressed would lose the click.
    const key = JSON.stringify([phone, this.computers, this.adding, this.copied]);
    if (key !== this.drawn || !this.element.firstChild) {
      this.drawn = key;
      this.element.replaceChildren(
        ...phone.requests.map((request) => this.request(request)),
        this.toggle(h("b", {}, "Devices"), phone.enabled, (enabled) => backend.setPhone(enabled), "Use tabmux from other devices"),
        ...this.page(phone),
        ...this.stayAwake(),
      );
    }
    this.place();
  }

  private request(request: PhoneRequest): HTMLElement {
    const answer = (allow: boolean) => run(backend.answerPhone(request.id, allow));
    return h("section", { class: "request" },
      request.laptop
        ? h("p", {}, h("b", {}, request.name), ` wants to connect. You can then use the terminals of each laptop on the other. Allow it only if ${request.name} shows this number:`)
        : h("p", {}, h("b", {}, request.name), " wants to use your terminals. Allow it only if it shows this number:"),
      h("strong", {}, request.code),
      h("footer", {}, this.act("Refuse", "button", () => answer(false)), this.act("Allow", "button go", () => answer(true))),
    );
  }

  private page(phone: PhoneState): Node[] {
    if (!phone.enabled) {
      return [h("p", {}, "Use your terminals from your phone and your other laptops. Only devices signed in to your own Tailscale can reach this one, and each new one has to be allowed here.")];
    }
    const devices = phone.devices.map((device) => this.device(device));
    if (phone.problem) return [...devices, h("p", { class: "problem" }, phone.problem), ...this.fix(phone)];
    const [address, other] = phone.addresses;
    if (!address) return [...devices, h("p", {}, "Starting…")];
    const intro = h("p", {}, "Your phone, your other laptops and your servers, over Tailscale.");
    // Whoever asks has already found the page.
    if (phone.requests.length > 0) return [intro, ...devices];
    if (!this.adding) {
      const add = h("button", { class: "choice", id: "btn-add-phone" }, icon("plus", 2), h("span", {}, h("b", {}, "Add a phone")));
      add.addEventListener("click", () => {
        this.adding = true;
        this.draw();
      });
      return [intro, ...devices, add];
    }
    return [intro, ...devices,
      qrCode(address),
      this.act(this.copied ? "Copied" : address, "address", () => this.copy(address), "Copy the address"),
      h("p", {}, "Scan this with the phone. Tailscale has to be on there too, with the same account.",
        other && ` If it does not open: ${other}`),
      h("p", {}, "Another laptop shows up in the list by itself once you switch this on there too, and a server after tabmux server on."),
    ];
  }

  private fix({ fix }: PhoneState): Node[] {
    if (!fix) return [];
    if ("open" in fix) {
      return [this.act("Get Tailscale", "address", () => run(backend.openExternalUrl(fix.open)), fix.open),
        h("p", {}, "Install it here and on your phone, and sign in to the same account on both.")];
    }
    return [this.act(this.copied ? "Copied" : fix.run, "address command", () => this.copy(fix.run), "Copy the command"),
      h("p", {}, "Run this in a terminal tab. The page starts by itself a few seconds later.")];
  }

  private device(device: PhoneState["devices"][number]): HTMLElement {
    return h("div", { class: "device" },
      icon(device.server ? "server" : device.laptop ? "laptop" : "phone", 2),
      h("span", {}, device.name, device.server && h("small", {}, "Runs without a window")),
      h("small", {}, device.connected ? "connected" : "not connected"),
      this.act("Remove", "link", () => run(backend.forgetPhone(device.id))),
    );
  }

  private stayAwake(): Node[] {
    if (this.computers.length === 0) return [];
    const several = this.computers.length > 1;
    return [separator(), h("h3", {}, "Stay awake"), ...this.computers.map(({ id, name, isServer, awake }) => {
      const choices = AWAKE_CHOICES.map(([when, text]) => {
        const button = h("button", { "aria-pressed": String(when === awake.when) }, text);
        button.addEventListener("click", () => run(backend.setStayAwake(id, when)));
        return button;
      });
      return h("section", { class: "awake" },
        several && h("b", {}, name),
        h("div", { class: "segments", role: "group", "aria-label": `When ${name} stays awake` }, ...choices),
        h("p", {}, awakeText(awake, isServer)),
      );
    })];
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
    const button = h("button", { class: className, title: label ?? false }, text);
    button.addEventListener("click", action);
    return button;
  }

  private toggle(text: HTMLElement, on: boolean, change: (on: boolean) => Promise<void>, label?: string): HTMLElement {
    const button = h("button", { class: "switch", role: "switch", "aria-checked": String(on), "aria-label": label ?? false }, text, h("i", {}));
    button.addEventListener("click", () => run(change(!on)));
    return button;
  }

  /** Call after the sidebar changed. */
  public place(): void {
    if (!this.isOpen) return;
    const { left, top, height } = this.button.getBoundingClientRect();
    // The button is gone while the list is hidden.
    this.element.style.left = `${Math.max(8, Math.round(left))}px`;
    this.element.style.bottom = `${height > 0 ? Math.round(window.innerHeight - top + 6) : 8}px`;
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
  const code = h("div", { class: "code", role: "img", "aria-label": `QR code for ${text}` });
  code.append(svg);
  return code;
}
