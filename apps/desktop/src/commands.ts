// Ctrl+K command palette: every page, setting and action in one box (plan §20).
// Matching is fuzzy (letters in order) and understands a few Roman Urdu words.
import { esc, type Settings } from "./shared";

export interface Command { id: string; title: string; hint?: string; words: string; run: () => void | Promise<void> }

/** Roman Urdu / everyday words -> words that appear in command titles. */
const SYN: Record<string, string> = {
  andhera: "dark", andheri: "dark", raat: "dark", roshan: "light", ujala: "light", safed: "light", garam: "warm",
  wapas: "undo", khol: "open", kholo: "open", dhoondo: "search", talash: "search", tarteeb: "settings",
  jagah: "position", beech: "center", upar: "top", neeche: "bottom", mouse: "mouse", chabi: "hotkey", button: "hotkey",
  andar: "inside", parho: "inside", folder: "folder", copy: "copy", rasta: "path",
};

export function score(text: string, q: string): number {
  const t = text.toLowerCase();
  const query = q.toLowerCase().trim();
  if (!query) return 1;
  let total = 0;
  for (const raw of query.split(/\s+/)) {
    const w = SYN[raw] ?? raw;
    const at = t.indexOf(w);
    if (at >= 0) { total += 100 - Math.min(at, 50) + w.length; continue; }
    // letters in order (fuzzy)
    let i = 0, gaps = 0, last = -1;
    for (const ch of w) {
      const j = t.indexOf(ch, i);
      if (j < 0) return 0;
      if (last >= 0) gaps += j - last - 1;
      last = j; i = j + 1;
    }
    total += Math.max(1, 40 - gaps);
  }
  return total;
}

export function filter(cmds: Command[], q: string, max = 12): Command[] {
  return cmds.map((c) => [c, score(`${c.title} ${c.words}`, q)] as const)
    .filter(([, s]) => s > 0).sort((a, b) => b[1] - a[1]).slice(0, max).map(([c]) => c);
}

/** Commands for settings, built from the live settings so the current choice is marked. */
export function settingCommands(get: () => Settings, set: (s: Settings) => Promise<void>): Command[] {
  const mk = (key: keyof Settings, label: string, words: string, opts: [string, string][]) =>
    opts.map(([v, l]): Command => ({
      id: `${key}:${v}`, title: `${label}: ${l}`, words, hint: String(get()[key] ?? "") === v ? "current" : undefined,
      run: async () => { await set({ ...get(), [key]: v } as Settings); },
    }));
  return [
    ...mk("theme", "Theme", "colour color look appearance", [["dark", "Dark glass"], ["light", "Light clean"], ["warm", "Warm soft depth"], ["system", "Follow Windows"]]),
    ...mk("density", "Rows", "density compact size spacing", [["compact", "Compact"], ["dense", "Dense"], ["comfortable", "Comfortable"]]),
    ...mk("quick_position", "Quick Search position", "popup box place where screen", [["top", "Top center"], ["center", "Center"], ["mouse", "Near mouse"], ["bottom", "Bottom center"], ["last", "Where I left it"]]),
    ...mk("hotkey", "Quick Search hotkey", "shortcut keyboard key", [["", "Automatic"], ["ctrl+alt+space", "Ctrl+Alt+Space"], ["ctrl+shift+space", "Ctrl+Shift+Space"], ["alt+shift+f", "Alt+Shift+F"], ["ctrl+alt+f", "Ctrl+Alt+F"]]),
  ];
}

/** The palette overlay. Returns open() / close(). */
export function palette(all: () => Command[]) {
  const wrap = document.createElement("div");
  wrap.className = "palette hidden";
  wrap.innerHTML = `<div class="pal" role="dialog" aria-label="Command palette">
    <input class="palin" placeholder="Type a command or setting…   e.g. dark · position · hotkey · inside" aria-label="Command" spellcheck="false" />
    <div class="pallist" role="listbox"></div>
    <div class="palfoot"><span>↑↓ choose</span><span>Enter run</span><span>Esc close</span></div></div>`;
  document.body.appendChild(wrap);
  const input = wrap.querySelector<HTMLInputElement>(".palin")!;
  const list = wrap.querySelector<HTMLElement>(".pallist")!;
  let shown: Command[] = [], sel = 0;

  const draw = () => {
    shown = filter(all(), input.value);
    sel = Math.min(sel, Math.max(0, shown.length - 1));
    list.innerHTML = shown.length ? shown.map((c, i) => `<div class="palrow${i === sel ? " sel" : ""}" role="option" aria-selected="${i === sel}" data-i="${i}">
      <span>${esc(c.title)}</span>${c.hint ? `<span class="palhint">${esc(c.hint)}</span>` : ""}</div>`).join("")
      : `<div class="qempty">No command matches “${esc(input.value)}”.</div>`;
    list.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
  };
  const close = () => { wrap.classList.add("hidden"); };
  const runSel = async () => { const c = shown[sel]; if (!c) return; close(); await c.run(); };

  input.addEventListener("input", () => { sel = 0; draw(); });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { e.preventDefault(); close(); }
    else if (e.key === "ArrowDown") { e.preventDefault(); sel = Math.min(shown.length - 1, sel + 1); draw(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); sel = Math.max(0, sel - 1); draw(); }
    else if (e.key === "Enter") { e.preventDefault(); runSel(); }
  });
  list.addEventListener("click", (e) => {
    const r = (e.target as HTMLElement).closest<HTMLElement>(".palrow");
    if (r) { sel = +r.dataset.i!; runSel(); }
  });
  wrap.addEventListener("mousedown", (e) => { if (e.target === wrap) close(); });

  return {
    open: (prefill = "") => { wrap.classList.remove("hidden"); input.value = prefill; sel = 0; draw(); input.focus(); input.select(); },
    close,
    isOpen: () => !wrap.classList.contains("hidden"),
  };
}
