import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { api, applyLook, badge, esc, fmtSize, folderOf, highlight, ICON, INSIDE_TAG, MARK, type Item, type Settings } from "./shared";
import { filter, settingCommands, type Command } from "./commands";

const q = document.getElementById("q") as HTMLInputElement;
const list = document.getElementById("list")!;
(document.getElementById("mark")!).innerHTML = MARK.replace("<svg", '<svg class="mark"');

let items: Item[] = [];
let sel = 0, seq = 0, timer = 0;
let note = "";
let settings: Settings | null = null;
let cmds: Command[] = [];

// "> something" turns the box into the command list (same commands as Ctrl+K)
const quickCommands = (): Command[] => [
  { id: "open:main", title: "Open the Sortwyn window", words: "main full app khol", run: () => api.openMainWith("") },
  { id: "note:hint", title: "Quick note: type  > note your text", words: "note likho yaad remember save", run: () => { q.value = "> note "; q.focus(); drawCmds(); } },
  ...settingCommands(() => settings!, async (s) => { settings = await api.setSettings(s); applyLook(settings); }),
];
const isCmd = () => q.value.trimStart().startsWith(">");

function drawCmds() {
  // "> note buy milk" saves a note straight from anywhere
  const m = /^>\s*note\s+(.+)$/is.exec(q.value.trim());
  cmds = m ? [{ id: "quick-note", title: `Save as a note: ${m[1].slice(0, 60)}`, hint: "Enter", words: "", run: async () => {
    await invoke("notes_save", { note: { kind: "free", title: m[1].split(/\r?\n/)[0].slice(0, 80), body: m[1] } });
    q.value = ""; api.hideQuick();
  } }] : filter(quickCommands(), q.value.trimStart().slice(1), 8);
  sel = Math.min(sel, Math.max(0, cmds.length - 1));
  list.innerHTML = cmds.length ? cmds.map((c, i) => `<div class="qrow${i === sel ? " sel" : ""}" role="option" aria-selected="${i === sel}" data-i="${i}">
      <span class="badge" style="background:#127c74" aria-hidden="true">&gt;</span><div class="t"><b>${esc(c.title)}</b>${c.hint ? `<small>${esc(c.hint)}</small>` : ""}</div><span></span><span></span></div>`).join("")
    : `<div class="qempty">No command matches.</div>`;
}

function draw() {
  if (isCmd()) { drawCmds(); return; }
  list.innerHTML = items.length
    ? items.map((it, i) => `<div class="qrow${i === sel ? " sel" : ""}" role="option" aria-selected="${i === sel}" data-i="${i}" title="Double-click to open">
        ${badge(it)}<div class="t"><b>${esc(it.name)}${it.inside ? INSIDE_TAG : ""}</b><small>${it.inside && it.snippet ? highlight(it.snippet, q.value) : esc(folderOf(it.path))}</small></div>
        <span class="num mono">${fmtSize(it.size, it.dir)}</span>
        <button type="button" class="reveal" data-reveal="${i}" title="Open its folder" aria-label="Open the folder of ${esc(it.name)}">${ICON.folderArrow}</button></div>`).join("")
    : q.value.trim() ? `<div class="qempty">${esc(note || "Nothing found.")}</div>` : `<div class="qempty">Type to search every file. Same filters as the main window: <span class="mono">ext:pdf · size:&gt;1gb · dm:today</span></div>`;
  list.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
}

async function run() {
  if (isCmd()) { sel = 0; draw(); return; }
  const text = q.value.trim();
  const my = ++seq;
  if (!text) { items = []; note = ""; draw(); return; }
  try {
    const r = await api.search(text, 8, "name", false);
    if (my !== seq) return;
    items = r.items; sel = 0;
    note = r.error ?? (r.mode === "building" ? "Building the index… results appear in a moment." : "");
  } catch (e) { if (my === seq) { items = []; note = String(e); } }
  draw();
}

q.addEventListener("input", () => { clearTimeout(timer); timer = window.setTimeout(run, 40); });

async function act(kind: "open" | "reveal" | "copy") {
  const it = items[sel];
  if (!it) return;
  try {
    if (kind === "copy") { await navigator.clipboard.writeText(it.path); return; }
    if (kind === "open") await api.open(it.path); else await api.reveal(it.path);
    await api.hideQuick();
  } catch (e) { note = String(e); items = []; draw(); }
}

q.addEventListener("keydown", (e) => {
  if (e.key === "Escape") { e.preventDefault(); api.hideQuick(); }
  else if (e.key === "ArrowDown") { e.preventDefault(); mark(Math.min((isCmd() ? cmds.length : items.length) - 1, sel + 1)); list.querySelector(".sel")?.scrollIntoView({ block: "nearest" }); }
  else if (e.key === "ArrowUp") { e.preventDefault(); mark(Math.max(0, sel - 1)); list.querySelector(".sel")?.scrollIntoView({ block: "nearest" }); }
  else if (e.key === "Enter" && isCmd()) { e.preventDefault(); const c = cmds[sel]; if (c) { q.value = ""; Promise.resolve(c.run()).then(draw); } }
  else if (e.key === "Enter") { e.preventDefault(); act(e.ctrlKey ? "reveal" : "open"); }
  else if (e.key === "Tab") { e.preventDefault(); api.openMainWith(q.value); }
  else if (e.key.toLowerCase() === "c" && e.ctrlKey && q.selectionStart === q.selectionEnd && items.length) { e.preventDefault(); act("copy"); }
});
/** Moves the highlight without redrawing the rows (a redraw between two clicks breaks double-click). */
function mark(i: number) {
  sel = i;
  list.querySelectorAll<HTMLElement>(".qrow").forEach((r) => {
    const on = +r.dataset.i! === i;
    r.classList.toggle("sel", on);
    r.setAttribute("aria-selected", String(on));
  });
}
list.addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  const rv = t.closest<HTMLElement>("[data-reveal]");
  if (rv) { e.stopPropagation(); sel = +rv.dataset.reveal!; act("reveal"); return; }
  const r = t.closest<HTMLElement>(".qrow");
  if (r && isCmd()) { const c = cmds[+r.dataset.i!]; if (c) { q.value = ""; Promise.resolve(c.run()).then(draw); } return; }
  if (r) { mark(+r.dataset.i!); q.focus(); }
});
list.addEventListener("dblclick", (e) => {
  if (isCmd()) return;
  if ((e.target as HTMLElement).closest("[data-reveal]")) return;
  const r = (e.target as HTMLElement).closest<HTMLElement>(".qrow");
  if (r) { sel = +r.dataset.i!; act("open"); }
});

listen("quick-open", () => { q.focus(); q.select(); });
listen<Settings>("settings-changed", (e) => { settings = e.payload; applyLook(e.payload); });

(async () => { settings = await api.getSettings(); applyLook(settings); draw(); })();
