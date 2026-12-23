import { newId } from "./outbox";

/** Agents often name a file before they write it. */
const ASK_AGAIN_MS = 4_000;

/** Which names on the screen lead to files that can be shown. Only the laptop knows. */
export class FileNames {
  private readonly known = new Map<string, { exists: boolean; askedAt: number }>();
  private readonly asked = new Map<string, string[]>();

  /** `ask` returns false without a connection. */
  constructor(private readonly ask: (id: string, names: string[]) => boolean) {}

  /** These are on the screen now. Returns the ones that lead somewhere. */
  public see(names: string[], now: number): Set<string> {
    const wanted = [...new Set(names)].filter((name) => {
      const known = this.known.get(name);
      return !known || (!known.exists && now - known.askedAt > ASK_AGAIN_MS);
    });
    const id = newId();
    if (wanted.length > 0 && this.ask(id, wanted)) {
      this.asked.set(id, wanted);
      for (const name of wanted) this.known.set(name, { exists: false, askedAt: now });
    }
    return new Set(names.filter((name) => this.known.get(name)?.exists));
  }

  public answered(id: string, existing: string[]): void {
    for (const name of this.asked.get(id) ?? []) {
      this.known.get(name)!.exists = existing.includes(name);
    }
    this.asked.delete(id);
  }

  /** For another tab, where names start in another folder. */
  public clear(): void {
    this.known.clear();
    this.asked.clear();
  }
}
