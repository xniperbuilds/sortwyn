import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { api, applyLook, badge, esc, fmtDate, fmtSize, folderOf, highlight, ICON, INSIDE_TAG, MARK, type Item, type Settings } from "./shared";
import { palette, settingCommands, type Command } from "./commands";
import { drawTimeline, enterOrganize, initOrganize, organizeFolder } from "./organize";
import { enterDrives, initDrives, initDrivesExtra } from "./drives";
import { dupesFolder, enterDupes, initDupes } from "./dupes";
import { enterLibrary, initLibrary } from "./library";
import { enterSpace, initSpace } from "./space";
import { enterNotes, initNotes, loadNotes, newNote, type Note } from "./notes";
import { onboard, openGuide, pickLeaveAlone } from "./onboard";

initOrganize();
initDrives();
initDrivesExtra((p) => show(p));
initDupes();
initLibrary();
initSpace();
initNotes();

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
$("brand").innerHTML = `${MARK}<span>Sortwyn</span>`;
for (const [id, ic] of [["ic-search", ICON.search], ["ic-search2", ICON.search], ["ic-search3", ICON.search], ["ic-settings", ICON.settings], ["ic-panel", ICON.panel]] as const) $(id).innerHTML = ic;

let settings: Settings;
let items: Item[] = [];
let total = 0, approx = false, ms = 0, mode = "", error: string | null = null, inside = 0;
let contentRoots: string[] = [], contentStatus = "";
let sel = 0;
let sort = "name", desc = false;
let seq = 0;
let chip = "all";

// ---------- type chips (each is just extra query text) ----------
const CHIPS: [string, string, string][] = [
  ["all", "All", ""],
  ["docs", "Docs", "ext:pdf;doc;docx;xls;xlsx;ppt;pptx;txt;md;odt;ods;csv;rtf"],
  ["pics", "Pictures", "ext:jpg;jpeg;png;gif;webp;heic;bmp;svg;raw;cr2;nef"],
  ["video", "Video", "ext:mp4;mkv;mov;avi;webm;wmv;m4v"],
  ["audio", "Audio", "ext:mp3;wav;flac;m4a;ogg;aac;wma"],
  ["arch", "Archives", "ext:zip;rar;7z;tar;gz;iso"],
  ["apps", "Apps", "ext:exe;msi;appx;msix;bat;cmd"],
  ["folders", "Folders", "folder:"],
];
$("chips").innerHTML = CHIPS.map(([k, l]) => `<button type="button" class="chip" data-chip="${k}" aria-pressed="${k === "all"}">${l}</button>`).join("");
$("chips").addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-chip]");
  if (!b) return;
  chip = b.dataset.chip!;
  document.querySelectorAll<HTMLButtonElement>("[data-chip]").forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
  run();
});

// ---------- search ----------
const q = $<HTMLInputElement>("q");
let timer = 0;
q.addEventListener("input", () => { clearTimeout(timer); timer = window.setTimeout(run, 60); });

async function run() {
  const text = q.value.trim();
  const extra = CHIPS.find((c) => c[0] === chip)?.[2] ?? "";
  const full = text ? `${text} ${extra}`.trim() : extra;
  const my = ++seq;
  if (!full) { items = []; total = 0; error = null; sel = 0; render(); return; }
  try {
    const r = await api.search(full, 500, sort, desc);
    if (my !== seq) return; // a newer query already answered
    items = r.items; total = r.total; approx = r.approx; ms = r.ms; mode = r.mode; error = r.error; inside = r.inside; sel = 0;
  } catch (e) {
    if (my !== seq) return;
    items = []; total = 0; error = String(e);
  }
  $("list").scrollTop = 0;
  render();
}

// ---------- columns ----------
document.querySelectorAll<HTMLButtonElement>("[data-sort]").forEach((b) => b.addEventListener("click", () => {
  const k = b.dataset.sort!;
  if (sort === k) desc = !desc; else { sort = k; desc = k === "size" || k === "date"; }
  document.querySelectorAll<HTMLButtonElement>("[data-sort]").forEach((x) => {
    if (x.dataset.sort === sort) x.setAttribute("aria-sort", desc ? "descending" : "ascending"); else x.removeAttribute("aria-sort");
  });
  run();
}));

// ---------- virtual list ----------
const list = $("list"), spacer = $("spacer");
const rowH = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row")) || 28;

function render() {
  const h = rowH();
  spacer.style.height = `${items.length * h}px`;
  const top = list.scrollTop, view = list.clientHeight;
  const a = Math.max(0, Math.floor(top / h) - 8), b = Math.min(items.length, Math.ceil((top + view) / h) + 8);
  let html = "";
  for (let i = a; i < b; i++) {
    const it = items[i];
    html += `<div class="row${i === sel ? " sel" : ""}" role="option" aria-selected="${i === sel}" data-i="${i}" style="top:${i * h}px">
      <div class="name">${badge(it)}<span class="nm" title="${esc(it.name)}">${esc(it.name)}</span>${it.inside ? INSIDE_TAG : ""}${notePaths.has(it.path.toLowerCase()) ? `<span class="notemark" title="Has a note">📝</span>` : ""}<button type="button" class="reveal" data-reveal="${i}" title="Open its folder" aria-label="Open the folder of ${esc(it.name)}">${ICON.folderArrow}</button></div>
      ${it.inside && it.snippet
        ? `<div class="path snip" title="${esc(it.path)}">${highlight(it.snippet, q.value)}</div>`
        : `<div class="path" title="${esc(it.path)}">${esc(folderOf(it.path))}</div>`}
      <div class="num mono">${fmtSize(it.size, it.dir)}</div>
      <div class="num mono">${fmtDate(it.mtime)}</div></div>`;
  }
  spacer.innerHTML = items.length ? html : emptyState();
  foot();
}
list.addEventListener("scroll", () => requestAnimationFrame(render));
window.addEventListener("resize", () => requestAnimationFrame(render));

function emptyState(): string {
  if (error) return `<div class="empty"><h2>That search didn't parse</h2><p>${esc(error)}</p></div>`;
  if (q.value.trim() || chip !== "all") return `<div class="empty"><h2>Nothing found</h2><p>Try fewer words, or remove a filter.</p></div>`;
  return `<div class="empty"><h2>Find anything, instantly</h2>
    <p><code>invoice 2026</code> both words · <code>a | b</code> either · <code>!temp</code> not · <code>"exact phrase"</code></p>
    <p><code>*.pdf</code> · <code>ext:jpg;png</code> · <code>size:&gt;100mb</code> · <code>dm:lastweek</code> · <code>path:downloads</code> · <code>folder:</code></p>
    ${hotkeyLabel ? `<p>Press <code>${esc(hotkeyLabel)}</code> anywhere in Windows to search without opening this window.</p>` : ""}</div>`;
}

function foot() {
  const where = mode === "service" ? "All drives" : mode === "local" ? "Your folders (index service not running)" : mode === "building" ? "Building index…" : "";
  const n = total.toLocaleString();
  $("foot").innerHTML = error
    ? `<span class="err">${esc(error)}</span>`
    : items.length ? `<span>${n}${approx ? "+" : ""} results${inside ? ` · ${inside} found inside files` : ""}</span><span class="mono">${ms.toFixed(1)} ms</span><span>${where}</span><span style="margin-left:auto">Enter open · Ctrl+Enter show in folder · Ctrl+C copy path</span>`
    : `<span>${where}</span>`;
}

function select(i: number) {
  if (!items.length) return;
  sel = Math.max(0, Math.min(items.length - 1, i));
  const h = rowH(), y = sel * h;
  if (y < list.scrollTop) list.scrollTop = y;
  else if (y + h > list.scrollTop + list.clientHeight) list.scrollTop = y + h - list.clientHeight;
  render();
}

async function act(kind: "open" | "reveal" | "copy") {
  const it = items[sel];
  if (!it) return;
  try {
    if (kind === "open") await api.open(it.path);
    else if (kind === "reveal") await api.reveal(it.path);
    else await navigator.clipboard.writeText(it.path);
  } catch (e) { error = String(e); foot(); }
}

/** Highlight without redrawing (a redraw between two clicks breaks double-click). */
function mark(i: number) {
  sel = i;
  spacer.querySelectorAll<HTMLElement>(".row").forEach((r) => {
    const on = +r.dataset.i! === i;
    r.classList.toggle("sel", on);
    r.setAttribute("aria-selected", String(on));
  });
}
list.addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  const rv = t.closest<HTMLElement>("[data-reveal]");
  if (rv) { e.stopPropagation(); sel = +rv.dataset.reveal!; mark(sel); act("reveal"); return; }
  const r = t.closest<HTMLElement>(".row");
  if (r) mark(+r.dataset.i!);
});
list.addEventListener("dblclick", (e) => {
  if ((e.target as HTMLElement).closest("[data-reveal]")) return;
  const r = (e.target as HTMLElement).closest<HTMLElement>(".row");
  if (r) { sel = +r.dataset.i!; act("open"); }
});

function keys(e: KeyboardEvent) {
  const page = H("page-search");
  if (page) return;
  if (e.key === "ArrowDown") { e.preventDefault(); select(sel + 1); }
  else if (e.key === "ArrowUp") { e.preventDefault(); select(sel - 1); }
  else if (e.key === "PageDown") { e.preventDefault(); select(sel + Math.floor(list.clientHeight / rowH())); }
  else if (e.key === "PageUp") { e.preventDefault(); select(sel - Math.floor(list.clientHeight / rowH())); }
  else if (e.key === "Enter") { e.preventDefault(); act(e.ctrlKey ? "reveal" : "open"); }
  else if (e.key.toLowerCase() === "c" && e.ctrlKey && !window.getSelection()?.toString() && (document.activeElement !== q || q.selectionStart === q.selectionEnd)) { e.preventDefault(); act("copy"); }
}
const H = (id: string) => $(id).classList.contains("hidden");
q.addEventListener("keydown", keys);
list.addEventListener("keydown", keys);
// ---------- Ctrl+K command palette ----------
const commands = (): Command[] => [
  { id: "go:search", title: "Go to Search", words: "find files dhoondo", run: () => show("search") },
  { id: "help:guide", title: "Open the Sortwyn guide", words: "help guide tutorial how manual madad", run: openGuide },
  { id: "help:tour", title: "Show the welcome tour again", words: "help tour tutorial welcome intro start", run: () => onboard(() => settings, async (s) => { settings = await api.setSettings(s); applyLook(settings); await refreshStatus(); }) },
  { id: "go:settings", title: "Open Settings", words: "options preferences tarteeb", run: () => show("settings") },
  { id: "go:organize", title: "Organize: tidy Downloads", words: "sort clean arrange saaf tarteeb", run: () => show("organize") },
  { id: "go:drives", title: "Drive Clean-up: sort a messy USB or drive", words: "usb external hard disk clean saaf", run: () => show("drives") },
  { id: "go:library", title: "Library: all HTML pages, PDFs, videos… + favourites", words: "html library pages favourites fav collections folders pdf videos fonts apps scripts run", run: () => show("library") },
  { id: "go:dupes", title: "Duplicates: find exact copies", words: "duplicate copies same double space free recycle", run: () => show("dupes") },
  { id: "go:notes", title: "Notes: open my notes", words: "notes note vault passwords login card wifi likho yaad", run: () => show("notes") },
  ...(["free:New note", "checklist:New checklist", "temp:New temporary note (deletes in 24 h)", "login:New login", "copyboard:New copy board", "wifi:New Wi-Fi note"] as const).map((s) => { const [k, l] = s.split(":"); return { id: `note:${k}`, title: l, words: "note new create likho add", run: () => { show("notes"); newNote(k); } }; }),
  ...noteCache.map((n) => ({ id: `open-note:${n.id}`, title: `Note: ${n.title || "(untitled)"}`, words: `note ${n.tags.join(" ")} ${n.kind}`, run: () => { show("notes"); setTimeout(() => (document.querySelector(`[data-nid="${n.id}"]`) as HTMLElement | null)?.click(), 50); } })),
  { id: "go:space", title: "Free space: disk map + clean-up", words: "space disk full storage map size big folders junk temp installers clean jagah", run: () => show("space") },
  { id: "go:timeline", title: "Timeline: what was moved, undo", words: "history undo wapas kahan gayi", run: () => show("timeline") },
  { id: "go:inside", title: "Settings: Read inside documents", words: "content pdf ocr folders andar", run: () => { show("settings"); $<HTMLInputElement>("setq").value = "inside"; drawSettings(); } },
  { id: "quick:try", title: "Quick Search: open the box now", words: "popup try test", run: () => api.previewQuick() },
  { id: "sel:open", title: "Open the selected file", words: "launch run khol", hint: items[sel]?.name, run: () => act("open") },
  { id: "sel:reveal", title: "Show the selected file in its folder", words: "explorer reveal location", hint: items[sel]?.name, run: () => act("reveal") },
  { id: "sel:copy", title: "Copy the selected file's path", words: "clipboard rasta", hint: items[sel]?.name, run: () => act("copy") },
  { id: "ui:sidebar", title: "Collapse or expand the sidebar", words: "panel menu hide", run: () => { $("app").classList.toggle("collapsed"); } },
  ...settingCommands(() => settings, async (s) => { settings = await api.setSettings(s); applyLook(settings); await refreshStatus(); render(); }),
];
const pal = palette(commands);

document.addEventListener("keydown", (e) => {
  if (e.ctrlKey && e.key.toLowerCase() === "k") { e.preventDefault(); if (pal.isOpen()) pal.close(); else pal.open(); }
  if (e.ctrlKey && e.key.toLowerCase() === "f") { e.preventDefault(); show("search"); q.focus(); q.select(); }
});

// ---------- pages ----------
function show(page: string) {
  document.querySelectorAll<HTMLButtonElement>("[data-page]").forEach((b) => {
    if (b.dataset.page === page) b.setAttribute("aria-current", "page"); else b.removeAttribute("aria-current");
  });
  for (const p of ["search", "organize", "drives", "library", "notes", "dupes", "space", "timeline", "settings"]) $(`page-${p}`).classList.toggle("hidden", page !== p);
  if (page === "drives") enterDrives();
  if (page === "dupes") enterDupes();
  if (page === "library") enterLibrary();
  if (page === "space") enterSpace();
  if (page === "notes") enterNotes();
  if (page === "search") { q.focus(); render(); }
  if (page === "organize") enterOrganize();
  if (page === "timeline") drawTimeline();
  if (page === "settings") { loadViews().then(drawSettings); $<HTMLInputElement>("setq").focus(); }
}
document.querySelectorAll<HTMLButtonElement>("[data-page]").forEach((b) => b.addEventListener("click", () => show(b.dataset.page!)));
$("collapse").addEventListener("click", () => $("app").classList.toggle("collapsed"));

// ---------- settings (searchable) ----------
type Opt = [string, string];
interface Group { key: keyof Settings; title: string; words: string; opts: Opt[]; hint?: string; extra?: string }
let hotkeyLabel = "";
let appVersion = "";
invoke<string>("app_version").then((v) => { appVersion = v; }).catch(() => {});
let viewRows = "";
interface ViewRow { path: string; look: string; state: string; ts: number }
async function loadViews() {
  const rows = await invoke<ViewRow[]>("views_list").catch(() => [] as ViewRow[]);
  viewRows = rows.slice(0, 8).map((r) => `<div class="root"><span class="mono" title="${esc(r.path)}">${esc(r.path)}</span><span class="hint">${esc(r.look)}${r.state === "set" ? "" : ` · ${esc(r.state)}`}</span></div>`).join("")
    + (rows.length > 8 ? `<div class="hint">…and ${rows.length - 8} more</div>` : rows.length ? "" : `<div class="hint">No folder views set yet — open a folder in Explorer.</div>`);
}
const groups = (): Group[] => [
  { key: "theme", title: "Theme", words: "theme dark light warm system colour color andhera", opts: [["dark", "Dark glass"], ["light", "Light clean"], ["warm", "Warm soft depth"], ["system", "Follow Windows"]] },
  { key: "density", title: "Row density", words: "density compact dense comfortable rows size spacing", opts: [["compact", "Compact"], ["dense", "Dense"], ["comfortable", "Comfortable"]], hint: "Compact fits the most files on screen." },
  { key: "quick_position", title: "Quick Search position", words: "quick search popup box position place where screen mouse center top bottom", opts: [["top", "Top center"], ["center", "Center"], ["mouse", "Near mouse"], ["bottom", "Bottom center"], ["last", "Where I left it"]], hint: "Opens on the screen your mouse is on. “Where I left it”: drag the box by its top edge.", extra: `<button type="button" class="btn" id="tryquick">Try it</button>` },
  { key: "auto_enabled", title: "Auto organize", words: "auto automatic khud organize tidy downloads watch", opts: [["false", "Off — I choose (Suggest)"], ["true", "On"]],
    hint: "Only files at the top of each folder, never shortcuts or your own folders, only after the wait below. Every move shows in Timeline with Undo, and a file you put back is never moved again.",
    extra: `<div class="roots">${(settings.auto_folders?.length ? settings.auto_folders : ["Downloads (default)"]).map((r) => `<div class="root"><span class="mono">${esc(r)}</span>${settings.auto_folders?.includes(r)
      ? `<button type="button" class="iconbtn" data-rmauto="${esc(r)}" title="Stop watching this folder" aria-label="Stop watching ${esc(r)}">✕</button>` : ""}</div>`).join("")}</div>
      <div class="addroot"><input id="newauto" placeholder="Watch another folder, e.g. C:\\Users\\me\\Desktop" aria-label="Folder for Auto organize" spellcheck="false" /><button type="button" class="btn" id="addauto">Add folder</button></div>
      <div class="hint" style="margin-top:8px">Where sorted files go</div>
      <div class="seg"><button type="button" data-set="auto_into" data-val="inside" aria-pressed="${settings.auto_into === "inside"}">A “Sortwyn” folder inside each</button><button type="button" data-set="auto_into" data-val="same" aria-pressed="${settings.auto_into === "same"}">New folders right inside each</button><button type="button" data-set="auto_into" data-val="sortwyn" aria-pressed="${settings.auto_into === "sortwyn"}">My Sortwyn folder</button></div>
      <div class="hint" style="margin-top:8px">Wait after a file arrives</div>
      <div class="seg">${[[10, "10 minutes"], [30, "30 minutes"], [60, "1 hour"], [1440, "1 day"]].map(([v, l]) => `<button type="button" data-set="auto_wait_min" data-val="${v}" aria-pressed="${settings.auto_wait_min === v}">${l}</button>`).join("")}</div>
      <div class="hint" style="margin-top:8px">Never touch (nothing inside these folders moves)</div>
      <div class="roots">${(settings.auto_exclude ?? []).map((r) => `<div class="root"><span class="mono">${esc(r)}</span><button type="button" class="iconbtn" data-rmex="${esc(r)}" title="Let Sortwyn tidy this folder again" aria-label="Stop leaving ${esc(r)} alone">✕</button></div>`).join("") || `<div class="hint">None yet.</div>`}</div>
      <div class="addroot"><button type="button" class="btn ghost" id="pickleave">Pick folders to leave alone…</button><input id="newex" placeholder="…or type a folder, e.g. D:\\Work" aria-label="Folder to leave alone" spellcheck="false" /><button type="button" class="btn ghost" id="addex">Add</button></div>
      <div class="hint" style="margin-top:8px">Which files</div>
      <div class="seg"><button type="button" data-set="auto_everything" data-val="false" aria-pressed="${!settings.auto_everything}">Only ones Sortwyn is sure about</button><button type="button" data-set="auto_everything" data-val="true" aria-pressed="${settings.auto_everything}">Everything that has a place</button></div>` },
  { key: "folder_views", title: "Folder views", words: "view icons details explorer large thumbnails folder look view", opts: [["true", "On — set a fitting view once"], ["false", "Off"]],
    hint: "The first time a folder opens in Explorer: photos and videos get large icons, music details by name, documents details newest first, Downloads grouped by date. Change a folder's view yourself and Sortwyn never touches it again.",
    extra: `<div class="roots" id="viewrows">${viewRows}</div><button type="button" class="btn ghost" id="putback">Put back the views Sortwyn set</button>` },
  { key: "onboarded", title: "About Sortwyn", words: "about version license connect whatsapp telegram community channel xniperbuilds", opts: [],
    extra: `<div class="about"><div><b>Sortwyn ${esc(appVersion)}</b> · free and open source (GPL-3.0) · by XniperBuilds</div>
      <div class="connect"><div><b>Connect with us</b><span>News, new tools and help — join the community.</span></div>
        <button type="button" class="btn wa" data-link="wa" aria-label="Open our WhatsApp channel"><svg viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="M12 2a10 10 0 0 0-8.6 15.1L2 22l5-1.3A10 10 0 1 0 12 2Zm0 18.2a8.2 8.2 0 0 1-4.2-1.2l-.3-.2-3 .8.8-2.9-.2-.3A8.2 8.2 0 1 1 12 20.2Zm4.5-6.1c-.2-.1-1.5-.7-1.7-.8-.2-.1-.4-.1-.6.1l-.8 1c-.1.2-.3.2-.5.1a6.7 6.7 0 0 1-3.3-2.9c-.3-.4.2-.4.6-1.2.1-.2 0-.3 0-.4l-.8-1.8c-.2-.5-.4-.4-.6-.4h-.5a1 1 0 0 0-.7.3 3 3 0 0 0-.9 2.2 5.2 5.2 0 0 0 1.1 2.7 11.8 11.8 0 0 0 4.5 4c1.7.7 2.3.8 3.1.7.5-.1 1.5-.6 1.7-1.2.2-.6.2-1.1.2-1.2-.1-.1-.3-.2-.5-.3Z"/></svg>WhatsApp channel</button>
        <button type="button" class="btn tg" data-link="tg" aria-label="Open our Telegram"><svg viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="M21.9 4.3 18.8 19c-.2 1-.8 1.3-1.7.8l-4.6-3.4-2.2 2.1c-.3.3-.5.5-1 .5l.3-4.7 8.6-7.8c.4-.3-.1-.5-.6-.2L6.9 13 2.4 11.6c-1-.3-1-1 .2-1.5l17.9-6.9c.8-.3 1.6.2 1.4 1.1Z"/></svg>Telegram</button></div></div>` },
  { key: "onboarded", title: "Help", words: "help guide tutorial tour manual how madad", opts: [],
    extra: `<div class="seg"><button type="button" class="btn ghost" id="helpguide">Open the guide</button><button type="button" class="btn ghost" id="helptour">Show the welcome tour</button></div>` },
  { key: "start_with_windows", title: "Start with Windows", words: "startup boot login windows start tray background chalu", opts: [["true", "On — wait in the tray"], ["false", "Off"]],
    hint: "Sortwyn starts in the tray (no window) so the Quick Search hotkey, Auto mode and folder views work right away." },
  { key: "explorer_menu", title: "Explorer right-click", words: "right click context menu explorer organize search here duplicates shell", opts: [["true", "On"], ["false", "Off"]],
    hint: "Adds “Organize with Sortwyn”, “Search here with Sortwyn” and “Find duplicates here” when you right-click a folder, the empty space inside one, or a drive (Windows 11: under “Show more options”)." },
  { key: "content_roots", title: "Read inside documents", words: "inside content text pdf word excel ocr scan invoice read folders documents andar", opts: [], hint: contentStatus,
    extra: `<div class="roots">${contentRoots.map((r) => `<div class="root"><span class="mono">${esc(r)}</span>${(settings.content_roots ?? []).some((x) => x.toLowerCase() === r.toLowerCase())
      ? `<button type="button" class="iconbtn" data-rmroot="${esc(r)}" title="Stop reading this folder" aria-label="Stop reading ${esc(r)}">✕</button>` : `<span class="hint">always</span>`}</div>`).join("")}</div>
      <div class="addroot"><input id="newroot" placeholder="Add a folder, e.g. D:\\Office" aria-label="Folder to add" spellcheck="false" /><button type="button" class="btn" id="addroot">Add folder</button></div>
      <div class="hint">PDF (scans too, via Windows OCR), Word, Excel, PowerPoint and text files. Everything stays on this PC.</div>` },
  { key: "hotkey", title: "Quick Search hotkey", words: "hotkey shortcut keyboard key quick search", opts: [["", "Automatic (first free, then kept)"], ["ctrl+shift+space", "Ctrl+Shift+Space"], ["ctrl+alt+space", "Ctrl+Alt+Space"], ["alt+shift+f", "Alt+Shift+F"], ["ctrl+alt+f", "Ctrl+Alt+F"]], hint: `In use now: ${hotkeyLabel || "none free — choose another"}${settings.hotkey && !["ctrl+shift+space", "ctrl+alt+space", "alt+shift+f", "ctrl+alt+f"].includes(settings.hotkey) ? ` (your own: ${settings.hotkey})` : ""}`,
    extra: `<div class="addroot"><input id="hkrec" readonly placeholder="Record my own: click here, then press the keys (e.g. Ctrl+Alt+K)" aria-label="Record your own Quick Search hotkey" /><button type="button" class="btn" id="hksave" disabled>Use it</button></div>` },
];

function drawSettings() {
  const f = $<HTMLInputElement>("setq").value.trim().toLowerCase();
  $("groups").innerHTML = groups()
    .filter((g) => !f || (g.title + " " + g.words + " " + g.opts.map((o) => o[1]).join(" ")).toLowerCase().includes(f))
    .map((g) => `<section class="group"><h3>${g.title}</h3><div class="seg">${g.opts.map(([v, l]) =>
      `<button type="button" data-set="${g.key}" data-val="${v}" aria-pressed="${String(settings[g.key] ?? "") === v}">${l}</button>`).join("")}</div>
      ${g.hint ? `<div class="hint">${esc(g.hint)}</div>` : ""}${g.extra ? `<div style="margin-top:8px">${g.extra}</div>` : ""}</section>`).join("")
    || `<p class="hint">No setting matches “${esc(f)}”.</p>`;
  $("tryquick")?.addEventListener("click", () => api.previewQuick());
  $("helpguide")?.addEventListener("click", openGuide);
  document.querySelectorAll<HTMLButtonElement>("[data-link]").forEach((b) => b.addEventListener("click", () => invoke("open_link", { which: b.dataset.link }).catch(() => {})));
  $("helptour")?.addEventListener("click", () => onboard(() => settings, async (s) => { settings = await api.setSettings(s); applyLook(settings); await refreshStatus(); drawSettings(); }));
  // record your own hotkey: at least one of Ctrl/Alt plus one key
  const rec = document.getElementById("hkrec") as HTMLInputElement | null;
  let recorded = "";
  rec?.addEventListener("keydown", (e) => {
    e.preventDefault();
    if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;
    const key = e.code.startsWith("Key") ? e.code.slice(3) : e.code.startsWith("Digit") ? e.code.slice(5) : e.code === "Space" ? "Space" : /^F\d+$/.test(e.code) ? e.code : "";
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift"].filter(Boolean) as string[];
    if (!key || !(e.ctrlKey || e.altKey)) { rec.value = "Hold Ctrl or Alt (and maybe Shift), then a letter, number, F-key or Space"; recorded = ""; $<HTMLButtonElement>("hksave").disabled = true; return; }
    rec.value = [...mods, key].join("+");
    recorded = rec.value.toLowerCase();
    $<HTMLButtonElement>("hksave").disabled = false;
  });
  $("hksave")?.addEventListener("click", async () => {
    if (!recorded) return;
    settings = await api.setSettings({ ...settings, hotkey: recorded });
    await refreshStatus(); drawSettings();
  });
  $("addroot")?.addEventListener("click", async () => {
    const v = $<HTMLInputElement>("newroot").value.trim();
    if (!v) return;
    const before = (settings.content_roots ?? []).length;
    settings = await api.setSettings({ ...settings, content_roots: [...(settings.content_roots ?? []), v] });
    await refreshStatus();
    drawSettings();
    if ((settings.content_roots ?? []).length === before) {
      const h = document.createElement("div");
      h.className = "hint err"; h.textContent = `“${v}” is not a folder on this PC (or already included).`;
      $("groups").querySelector(".addroot")?.after(h);
    }
  });
}
$("setq").addEventListener("input", drawSettings);
$("groups").addEventListener("click", async (e) => {
  const rm = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-rmroot]");
  if (rm) {
    const r = rm.dataset.rmroot!.toLowerCase();
    settings = await api.setSettings({ ...settings, content_roots: (settings.content_roots ?? []).filter((x) => x.toLowerCase() !== r) });
    await refreshStatus(); drawSettings(); return;
  }
  const ra = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-rmauto]");
  if (ra) {
    settings = await api.setSettings({ ...settings, auto_folders: settings.auto_folders.filter((x) => x !== ra.dataset.rmauto) });
    drawSettings(); return;
  }
  const rx = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-rmex]");
  if (rx) { settings = await api.setSettings({ ...settings, auto_exclude: (settings.auto_exclude ?? []).filter((x) => x !== rx.dataset.rmex) }); drawSettings(); return; }
  if ((e.target as HTMLElement).id === "addex") {
    const v = $<HTMLInputElement>("newex").value.trim().replace(/^"|"$/g, "");
    if (v) { settings = await api.setSettings({ ...settings, auto_exclude: [...(settings.auto_exclude ?? []), v] }); drawSettings(); }
    return;
  }
  if ((e.target as HTMLElement).id === "pickleave") { pickLeaveAlone(() => settings, async (s) => { settings = await api.setSettings(s); drawSettings(); }); return; }
  if ((e.target as HTMLElement).id === "putback") {
    const n = await invoke<number>("views_put_back");
    await loadViews(); drawSettings();
    const h = document.createElement("div");
    h.className = "hint"; h.textContent = n ? `${n} folder${n === 1 ? "" : "s"} will get their old view back (open ones right away). Sortwyn leaves them alone from now on.` : "Nothing to put back.";
    $("putback")?.after(h);
    return;
  }
  if ((e.target as HTMLElement).id === "addauto") {
    const v = $<HTMLInputElement>("newauto").value.trim();
    if (!v) return;
    const before = settings.auto_folders.length;
    // the first folder added keeps Downloads (the default) in the list instead of replacing it
    const start = settings.auto_folders.length ? settings.auto_folders : [await invoke<string>("downloads_dir")];
    settings = await api.setSettings({ ...settings, auto_folders: [...start, v] });
    drawSettings();
    if (settings.auto_folders.length <= Math.max(before, 1)) {
      const h = document.createElement("div");
      h.className = "hint err"; h.textContent = `“${v}” can't be watched (not a folder, a Windows/program folder, or already listed).`;
      $("newauto").closest(".addroot")?.after(h);
    }
    return;
  }
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-set]");
  if (!b) return;
  const raw = b.dataset.val!;
  const val: string | boolean | number = ["auto_enabled", "folder_views", "explorer_menu", "start_with_windows", "auto_everything"].includes(b.dataset.set!) ? raw === "true" : b.dataset.set === "auto_wait_min" ? Number(raw) : raw;
  const next = { ...settings, [b.dataset.set!]: val } as Settings;
  settings = await api.setSettings(next);
  applyLook(settings);
  await refreshStatus();
  drawSettings();
  render();
});

// ---------- status ----------
async function refreshStatus() {
  try {
    const s = await api.status();
    hotkeyLabel = (s.hotkey ?? "").split("+").filter(Boolean).map((k) => k[0].toUpperCase() + k.slice(1)).join("+");
    contentRoots = s.content_roots; contentStatus = s.content;
    $("hk").textContent = hotkeyLabel ? `Quick: ${hotkeyLabel}` : "";
    $("hk").classList.toggle("hidden", !hotkeyLabel);
    $("status").textContent = (s.mode === "service" ? `${s.items.toLocaleString()} items · ${s.volumes.join(" ")} · live`
      : s.mode === "local" ? `${s.items.toLocaleString()} items in your folders · index service off`
      : "Building index…") + (s.content ? ` · ${s.content}` : "");
    if (mode === "building" && s.mode !== "building" && q.value) run();
  } catch { $("status").textContent = "Status unavailable"; }
}

listen<string>("set-query", (e) => { show("search"); q.value = e.payload; run(); });

// ---------- notes in search and Ctrl+K ----------
let noteCache: Note[] = [];
let notePaths = new Set<string>();
async function refreshNotes() {
  await loadNotes();
  noteCache = await invoke<Note[]>("notes_list").catch(() => []);
  notePaths = new Set(noteCache.filter((n) => n.path).map((n) => n.path!.toLowerCase()));
}
refreshNotes();
window.addEventListener("focus", refreshNotes);
window.addEventListener("notes-changed", () => { refreshNotes().then(() => render()); });

// ---------- Explorer right-click ----------
interface ShellAction { action: string; path: string }
function shellAction(a: ShellAction | null) {
  if (!a) return;
  const p = a.path.endsWith("\\") ? a.path : a.path + "\\";
  if (a.action === "organize") { show("organize"); organizeFolder(a.path); }
  else if (a.action === "dupes") { show("dupes"); dupesFolder(a.path); }
  else { show("search"); q.value = `path:"${p}" `; q.focus(); run(); }
}
listen<ShellAction>("shell-action", (e) => shellAction(e.payload));
invoke<ShellAction | null>("take_shell_action").then(shellAction).catch(() => {});

// Auto mode moved something: say so, with Undo right there (plan audit A3)
listen<{ batch: number; moved: number; folder: string }>("auto-organized", (e) => {
  const t = document.createElement("div");
  t.className = "toast";
  t.setAttribute("role", "status");
  const where = e.payload.folder.split("\\").pop() || e.payload.folder;
  t.innerHTML = `<span>Sortwyn tidied <b>${e.payload.moved}</b> file${e.payload.moved === 1 ? "" : "s"} in ${esc(where)}</span>
    <button type="button" class="btn ghost" data-undobatch="${e.payload.batch}">Undo</button>
    <button type="button" class="btn ghost" data-totimeline>View</button>
    <button type="button" class="iconbtn" aria-label="Close" data-closetoast>✕</button>`;
  // several at once (Downloads and Desktop in the same pass) stack instead of covering each other
  let stack = document.getElementById("toasts");
  if (!stack) { stack = document.createElement("div"); stack.id = "toasts"; stack.className = "toasts"; document.body.appendChild(stack); }
  stack.appendChild(t);
  t.addEventListener("click", (ev) => {
    const el = ev.target as HTMLElement;
    if (el.closest("[data-totimeline]")) show("timeline");
    if (el.closest("[data-closetoast],[data-undobatch],[data-totimeline]")) setTimeout(() => t.remove(), 50);
  });
  setTimeout(() => t.remove(), 20000);
});
listen<Settings>("settings-changed", (e) => { settings = e.payload; applyLook(settings); });

(async () => {
  settings = await api.getSettings();
  applyLook(settings);
  await refreshStatus();
  setInterval(refreshStatus, 5000);
  render();
  q.focus();
  // first run: the tour, then "organize Downloads and Desktop automatically?"
  if (!settings.onboarded) onboard(() => settings, async (s) => { settings = await api.setSettings(s); applyLook(settings); await refreshStatus(); });
})();
