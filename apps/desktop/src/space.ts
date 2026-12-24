// Free space page: disk map (biggest folders, click to go inside) + safe junk clean-up.
import { invoke } from "@tauri-apps/api/core";
import { api, esc, fmtSize, ICON } from "./shared";

interface Slice { name: string; path: string; size: number; files: number; dir: boolean }
interface MapOut { root: string; path: string; size: number; files: number; unreadable: number; items: Slice[] }
interface Drive { root: string; label: string; total: number; free: number; system: boolean }
interface Junk { path: string; size: number; kind: string; mtime: number }
interface JunkGroup { kind: string; label: string; items: Junk[]; size: number }

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
let tab: "map" | "junk" = "map";
let map: MapOut | null = null;
let junk: JunkGroup[] | null = null;
const offJunk = new Set<string>(); // paths the user un-ticked

function tabs() {
  $("spacetabs").querySelectorAll<HTMLElement>("[data-stab]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.stab === tab)));
  $("spacemap").classList.toggle("hidden", tab !== "map");
  $("spacejunk").classList.toggle("hidden", tab !== "junk");
}

// ---------- disk map ----------
async function drives() {
  const ds = await invoke<Drive[]>("list_drives").catch(() => [] as Drive[]);
  $("spacedrives").innerHTML = ds.map((d) => `<button type="button" class="chip" data-sroot="${esc(d.root)}">${esc(d.root)} ${esc(d.label || "Drive")} · ${fmtSize(d.free, false)} free</button>`).join("");
}

async function measure(root: string) {
  map = null;
  $("spacelist").innerHTML = `<div class="empty"><p>Measuring ${esc(root)}… a whole drive can take a minute.</p></div>`;
  $("spacecrumb").innerHTML = "";
  try { map = await invoke<MapOut>("space_scan", { root }); drawMap(); }
  catch (e) { $("spacelist").innerHTML = `<div class="empty"><h2>Can't measure</h2><p>${esc(String(e))}</p></div>`; }
}

async function open(path: string) {
  try { map = await invoke<MapOut>("space_open", { path }); drawMap(); } catch (e) { /* stays */ }
}

function drawMap() {
  if (!map) return;
  const m = map;
  // breadcrumb from the measured root down to here
  const parts: [string, string][] = [];
  let p = m.path;
  while (p.length >= m.root.length) {
    const cut = p.replace(/\\$/, "");
    parts.unshift([cut.slice(cut.lastIndexOf("\\") + 1) || cut, p]);
    if (p === m.root || cut.lastIndexOf("\\") < 0) break;
    const up = cut.slice(0, cut.lastIndexOf("\\"));
    p = up.length < m.root.replace(/\\$/, "").length ? m.root : (up.endsWith(":") ? up + "\\" : up);
  }
  $("spacecrumb").innerHTML = parts.map(([n, path], i) => i === parts.length - 1 ? `<b>${esc(n)}</b>` : `<button type="button" class="crumb" data-sopen="${esc(path)}">${esc(n)}</button>`).join(`<span class="sep">›</span>`)
    + `<span class="grow"></span><span class="mono">${fmtSize(m.size, false)} · ${m.files.toLocaleString()} files${m.unreadable ? ` · ${m.unreadable} folders not readable` : ""}</span>`;
  const max = Math.max(1, ...m.items.map((i) => i.size));
  $("spacelist").innerHTML = m.items.length ? m.items.map((i) => `<div class="srow${i.dir ? " dir" : ""}" ${i.dir ? `data-sopen="${esc(i.path)}" role="button" tabindex="0"` : ""}>
      <span class="sname">${i.dir ? ICON.folder : ""}<span title="${esc(i.path || i.name)}">${esc(i.name)}</span></span>
      <span class="sbar"><i style="width:${(i.size / max) * 100}%"></i></span>
      <span class="num mono">${fmtSize(i.size, false)}</span><span class="pct mono">${m.size ? ((i.size / m.size) * 100).toFixed(1) : "0"}%</span>
      ${i.path ? `<button type="button" class="iconbtn" data-sreveal="${esc(i.path)}" title="Show in Explorer" aria-label="Show ${esc(i.name)} in Explorer">${ICON.folder}</button>` : `<span></span>`}</div>`).join("")
    : `<div class="empty"><p>Nothing in here.</p></div>`;
}

// ---------- junk ----------
async function findJunk() {
  junk = null; offJunk.clear();
  $("junkfoot").innerHTML = "";
  $("junklist").innerHTML = `<div class="empty"><p>Looking in Downloads, Temp and your folders…</p></div>`;
  junk = await invoke<JunkGroup[]>("junk_find").catch(() => []);
  // empty folders are the user's call: some apps expect them to be there
  junk.filter((g) => g.kind === "EmptyFolder").forEach((g) => g.items.forEach((i) => offJunk.add(i.path)));
  drawJunk();
}

function drawJunk() {
  if (!junk) return;
  const chosen = junk.flatMap((g) => g.items).filter((j) => !offJunk.has(j.path));
  const bytes = chosen.reduce((s, j) => s + j.size, 0);
  $("junkmeta").innerHTML = `<span>${junk.reduce((s, g) => s + g.items.length, 0)} items · ${fmtSize(junk.reduce((s, g) => s + g.size, 0), false)}</span><span class="grow"></span>
    <button type="button" class="btn" id="junkgo" ${chosen.length ? "" : "disabled"}>Clean ${chosen.length} item${chosen.length === 1 ? "" : "s"} · ${fmtSize(bytes, false)}</button>`;
  if (!junk.length) { $("junklist").innerHTML = `<div class="empty"><h2>Nothing to clean</h2><p>No old installers, unfinished downloads, old temp files or empty folders.</p></div>`; return; }
  $("junklist").innerHTML = junk.map((g) => `<section class="ogroup"><h3><input type="checkbox" data-jgroup="${g.kind}" ${g.items.every((j) => !offJunk.has(j.path)) ? "checked" : ""} aria-label="Clean all of: ${esc(g.label)}" /><span>${esc(g.label)}</span><small>${g.items.length} · ${fmtSize(g.size, false)}</small></h3>
    ${g.items.slice(0, 300).map((j) => `<label class="orow"><input type="checkbox" data-jpath="${esc(j.path)}" ${offJunk.has(j.path) ? "" : "checked"} />
      <span class="nm" title="${esc(j.path)}">${esc(j.path.slice(j.path.lastIndexOf("\\") + 1))}</span><span class="why" title="${esc(j.path)}">${esc(j.path.slice(0, j.path.lastIndexOf("\\")))}</span>
      <span class="num mono">${g.kind === "EmptyFolder" ? "—" : fmtSize(j.size, false)}</span></label>`).join("")}
    ${g.items.length > 300 ? `<p class="hint">…and ${g.items.length - 300} more (all included).</p>` : ""}</section>`).join("");
}

async function cleanJunk() {
  if (!junk) return;
  const paths = junk.flatMap((g) => g.items).filter((j) => !offJunk.has(j.path)).map((j) => j.path);
  if (!paths.length) return;
  $<HTMLButtonElement>("junkgo").disabled = true;
  $("junkfoot").innerHTML = `<span>Checking each item again and cleaning…</span>`;
  const r = await invoke<{ removed: number; freed: number; skipped: [string, string][] }>("junk_clean", { paths }).catch((e) => ({ removed: 0, freed: 0, skipped: [["", String(e)]] as [string, string][] }));
  await findJunk();
  $("junkfoot").innerHTML = `<span class="okmsg">${r.removed} cleaned · ${fmtSize(r.freed, false)} freed${r.skipped.length ? ` · ${r.skipped.length} left (${esc(r.skipped[0][1])})` : ""}</span><span class="hint">Files went to the Recycle Bin.</span>`;
}

export function initSpace() {
  $("ic-space").innerHTML = ICON.space;
  $("spacetabs").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-stab]");
    if (!b) return;
    tab = b.dataset.stab as "map" | "junk";
    tabs();
    if (tab === "junk" && !junk) findJunk();
  });
  $("spacedrives").addEventListener("click", (e) => { const b = (e.target as HTMLElement).closest<HTMLElement>("[data-sroot]"); if (b) measure(b.dataset.sroot!); });
  const go = () => { const v = $<HTMLInputElement>("spacefolder").value.trim(); if (v) measure(v); };
  $("spacego").addEventListener("click", go);
  $("spacefolder").addEventListener("keydown", (e) => { if (e.key === "Enter") go(); });
  const onMap = (e: Event) => {
    const t = e.target as HTMLElement;
    const r = t.closest<HTMLElement>("[data-sreveal]");
    if (r) { e.stopPropagation(); api.reveal(r.dataset.sreveal!).catch(() => {}); return; }
    const o = t.closest<HTMLElement>("[data-sopen]");
    if (o) open(o.dataset.sopen!);
  };
  $("spacelist").addEventListener("click", onMap);
  $("spacecrumb").addEventListener("click", onMap);
  $("spacelist").addEventListener("keydown", (e) => { if (e.key === "Enter") onMap(e); });
  $("junklist").addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.dataset.jpath) { if (t.checked) offJunk.delete(t.dataset.jpath); else offJunk.add(t.dataset.jpath); }
    if (t.dataset.jgroup) { const g = junk?.find((x) => x.kind === t.dataset.jgroup); g?.items.forEach((j) => (t.checked ? offJunk.delete(j.path) : offJunk.add(j.path))); }
    drawJunk();
  });
  document.addEventListener("click", (e) => { if ((e.target as HTMLElement).id === "junkgo") cleanJunk(); });
}

export function enterSpace() { tabs(); drives(); }
