// Duplicates page: exact copies (byte for byte) or look-alike photos; keep one per set, the rest
// to the Recycle Bin.
import { invoke } from "@tauri-apps/api/core";
import { badge, esc, fmtSize, ICON } from "./shared";

interface ExactReport { groups: { id: number; size: number; files: { path: string; mtime: number; keep: boolean }[]; sure: boolean }[]; files_seen: number; wasted: number; skipped_cloud: number }
interface AlikeReport { groups: { id: number; photos: { path: string; size: number; w: number; h: number; mtime: number; keep: boolean }[] }[]; looked_at: number; unreadable: number; skipped_cloud: number }
interface VFile { path: string; mtime: number; keep: boolean; size: number; w?: number; h?: number }
interface VGroup { id: number; files: VFile[]; sure: boolean }

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
let roots: string[] = [];
let minKb = 100;
let mode: "exact" | "alike" = "exact";
let groups: VGroup[] | null = null;
let stats = "";
const off = new Set<number>(); // sets the user un-ticked (or never ticked)

const nameOf = (p: string) => p.slice(p.lastIndexOf("\\") + 1);
const dirOf = (p: string) => p.slice(0, p.lastIndexOf("\\"));

function drawRoots() {
  $("duperoots").innerHTML = roots.map((r, i) => `<div class="root"><span class="mono">${esc(r)}</span><button type="button" class="iconbtn" data-rmdupe="${i}" title="Don't scan this folder" aria-label="Don't scan ${esc(r)}">✕</button></div>`).join("");
}

function plan(): { pairs: [string, string][]; bytes: number } {
  const pairs: [string, string][] = [];
  let bytes = 0;
  for (const g of groups ?? []) {
    if (off.has(g.id)) continue;
    const keep = g.files.find((f) => f.keep);
    if (!keep) continue;
    for (const f of g.files) if (!f.keep) { pairs.push([f.path, keep.path]); bytes += f.size; }
  }
  return { pairs, bytes };
}

function draw() {
  if (!groups) return;
  const { pairs, bytes } = plan();
  $("dupemeta").innerHTML = `<span>${stats}</span><span class="grow"></span><button type="button" class="btn" id="duperecycle" ${pairs.length ? "" : "disabled"}>Recycle ${pairs.length} file${pairs.length === 1 ? "" : "s"} · ${fmtSize(bytes, false)}</button>`;
  if (!groups.length) { $("dupelist").innerHTML = `<div class="empty"><h2>Nothing found</h2><p>${mode === "exact" ? "No two files here are exactly the same." : "No two photos here look the same."}</p></div>`; return; }
  const alike = mode === "alike";
  $("dupelist").innerHTML = groups.slice(0, alike ? 200 : 500).map((g) => `<section class="ogroup${off.has(g.id) ? " dupeoff" : ""}">
    <h3><input type="checkbox" data-dgroup="${g.id}" ${off.has(g.id) ? "" : "checked"} aria-label="Clean up this set" />${ICON.folder}<span>${esc(nameOf(g.files[0].path))}</span>
      <small>${g.files.length} ${alike ? "look-alikes · compare the pictures, then tick" : `copies · ${fmtSize(g.files[0].size, false)} each${g.sure ? "" : " · may be on purpose — tick to clean"}`}</small></h3>
    ${alike ? `<div class="thumbs">${g.files.map((f, i) => `<label class="thumb${f.keep ? " keep" : ""}" title="${esc(f.path)}">
        <img data-thumb="${esc(f.path)}" alt="${esc(nameOf(f.path))}" />
        <span class="tn"><input type="radio" name="keep${g.id}" data-dkeep="${g.id}:${i}" ${f.keep ? "checked" : ""} /> ${f.keep ? "keep" : "to Recycle Bin"}</span>
        <span class="tm mono">${f.w}×${f.h} · ${fmtSize(f.size, false)}</span><span class="tm" >${esc(nameOf(f.path))}</span></label>`).join("")}</div>`
    : g.files.map((f, i) => `<label class="orow"><input type="radio" name="keep${g.id}" data-dkeep="${g.id}:${i}" ${f.keep ? "checked" : ""} />
      ${badge({ path: f.path, name: nameOf(f.path), size: f.size, mtime: f.mtime, dir: false })}<span class="nm" title="${esc(f.path)}">${esc(nameOf(f.path))}</span>
      <span class="why" title="${esc(f.path)}">${esc(dirOf(f.path))}</span><span class="conf">${f.keep ? "keep" : "to Recycle Bin"}</span></label>`).join("")}</section>`).join("")
    + (groups.length > (alike ? 200 : 500) ? `<p class="hint">Showing the biggest ${alike ? 200 : 500} sets.</p>` : "");
  if (alike) watchThumbs();
}

// thumbnails are made by the app (small JPEGs), only for pictures scrolled into view
const thumbCache = new Map<string, string>();
let io: IntersectionObserver | null = null;
function watchThumbs() {
  io?.disconnect();
  io = new IntersectionObserver((es) => es.forEach(async (e) => {
    if (!e.isIntersecting) return;
    const img = e.target as HTMLImageElement;
    io?.unobserve(img);
    const p = img.dataset.thumb!;
    const url = thumbCache.get(p) ?? await invoke<string>("thumb", { path: p }).catch(() => "");
    if (url) { thumbCache.set(p, url); img.src = url; }
  }), { root: $("dupelist"), rootMargin: "300px" });
  $("dupelist").querySelectorAll<HTMLImageElement>("img[data-thumb]").forEach((i) => io!.observe(i));
}

async function scan() {
  if (!roots.length) { $("dupelist").innerHTML = `<div class="empty"><p>Add a folder to scan.</p></div>`; return; }
  groups = null; off.clear();
  $("dupemeta").innerHTML = ""; $("dupefoot").innerHTML = "";
  $("dupelist").innerHTML = `<div class="empty"><p>${mode === "exact" ? "Comparing files… only files of the same size are read." : "Looking at every photo… this takes a while for big folders."}</p></div>`;
  try {
    if (mode === "exact") {
      const r = await invoke<ExactReport>("dupes_scan", { roots, minKb });
      groups = r.groups.map((g) => ({ id: g.id, sure: g.sure, files: g.files.map((f) => ({ ...f, size: g.size })) }));
      // only sets whose extra copies clearly look like copies start ticked; the rest are the user's call
      groups.forEach((g) => { if (!g.sure) off.add(g.id); });
      stats = `<b>${r.groups.length}</b> sets of copies · <b>${fmtSize(r.wasted, false)}</b> taken by extra copies · ${r.files_seen.toLocaleString()} files looked at${r.skipped_cloud ? ` · ${r.skipped_cloud} online-only files skipped (not downloaded)` : ""}`;
    } else {
      const r = await invoke<AlikeReport>("similar_scan", { roots });
      groups = r.groups.map((g) => ({ id: g.id, sure: false, files: g.photos }));
      // look-alikes are never pre-ticked: templates (vouchers, forms) look alike but differ
      groups.forEach((g) => off.add(g.id));
      stats = `<b>${r.groups.length}</b> sets of look-alike photos · ${r.looked_at.toLocaleString()} photos looked at${r.unreadable ? ` · ${r.unreadable} could not be opened` : ""}${r.skipped_cloud ? ` · ${r.skipped_cloud} online-only skipped` : ""}`;
    }
    draw();
  } catch (e) { $("dupelist").innerHTML = `<div class="empty"><h2>Can't scan</h2><p>${esc(String(e))}</p></div>`; }
}

async function recycle() {
  const { pairs } = plan();
  if (!pairs.length) return;
  $<HTMLButtonElement>("duperecycle").disabled = true;
  $("dupefoot").innerHTML = `<span>Checking each file again and recycling…</span>`;
  try {
    const r = await invoke<{ recycled: number; freed: number; refused: [string, string][] }>(mode === "exact" ? "dupes_recycle" : "similar_recycle", { pairs });
    const msg = `${r.recycled} file${r.recycled === 1 ? "" : "s"} moved to the Recycle Bin · ${fmtSize(r.freed, false)} freed${r.refused.length ? ` · ${r.refused.length} left alone (${esc(r.refused[0][1])}${r.refused.length > 1 ? "…" : ""})` : ""}`;
    await scan();
    $("dupefoot").innerHTML = `<span class="okmsg">${msg}</span><span class="hint">Changed your mind? Restore from the Recycle Bin.</span>`;
  } catch (e) { $("dupefoot").innerHTML = `<span class="err">${esc(String(e))}</span>`; }
}

export function initDupes() {
  $("ic-dupes").innerHTML = ICON.dupes;
  $("duperoots").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-rmdupe]");
    if (b) { roots.splice(+b.dataset.rmdupe!, 1); drawRoots(); }
  });
  const add = () => { const v = $<HTMLInputElement>("dupenew").value.trim(); if (v && !roots.some((r) => r.toLowerCase() === v.toLowerCase())) { roots.push(v); drawRoots(); } $<HTMLInputElement>("dupenew").value = ""; };
  $("dupeadd").addEventListener("click", add);
  $("dupenew").addEventListener("keydown", (e) => { if (e.key === "Enter") add(); });
  $("dupemin").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-min]");
    if (!b) return;
    minKb = +b.dataset.min!;
    $("dupemin").querySelectorAll("[data-min]").forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
  });
  $("dupemode").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-dmode]");
    if (!b || b.dataset.dmode === mode) return;
    mode = b.dataset.dmode as "exact" | "alike";
    $("dupemode").querySelectorAll("[data-dmode]").forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
    $("dupemin").classList.toggle("hidden", mode === "alike");
    groups = null; $("dupelist").innerHTML = ""; $("dupemeta").innerHTML = ""; $("dupefoot").innerHTML = "";
  });
  $("dupescan").addEventListener("click", scan);
  $("dupelist").addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.dataset.dgroup) { const id = +t.dataset.dgroup; if (t.checked) off.delete(id); else off.add(id); draw(); }
    else if (t.dataset.dkeep && groups) {
      const [gid, i] = t.dataset.dkeep.split(":").map(Number);
      const g = groups.find((x) => x.id === gid)!;
      g.files.forEach((f, j) => (f.keep = j === i));
      draw();
    }
  });
  document.addEventListener("click", (e) => { if ((e.target as HTMLElement).id === "duperecycle") recycle(); });
}

/** Explorer right-click: "Find duplicates here". */
export function dupesFolder(path: string) { roots = [path]; drawRoots(); scan(); }

export async function enterDupes() {
  if (roots.length) return;
  const d = await invoke<string[]>("dupes_default_roots");
  // a right-click "Find duplicates here" may have set the folder while this was loading
  if (!roots.length) { roots = d; drawRoots(); }
}
