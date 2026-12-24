// Drive Clean-up page: choose a drive (or a messy folder), see before/after, apply, undo.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { badge, esc, fmtSize, ICON } from "./shared";

interface Drive { root: string; label: string; fs: string; kind: string; total: number; free: number; system: boolean; serial: number }
interface Rule { kind: string; target: string; votes: number; of: number }
interface Layout { rules: Rule[]; files_seen: number; learned_at: number }
interface Suggestion { id: number; src: string; name: string; size: number; dst_dir: string; folder: string; reason: string; confidence: number; auto: boolean; is_folder: boolean }
interface DrivePlan { root: string; suggestions: Suggestion[]; skipped: { src: string; name: string; why: string }[]; left_alone: number; after: [string, number][]; folders_scanned: number; files_seen: number }
interface Batch { id: number; ts: number; mode: string; moved: number; undone: number; failed: number }

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
let target = "";
// "like my PC" (the layout learned from this PC) or Sortwyn's own; into D:\Sortwyn or the drive root
let likePc = localStorage.getItem("sw.likepc") !== "0";
let atRoot = localStorage.getItem("sw.atroot") === "1";
let layout: Layout | null = null;
let plan: DrivePlan | null = null;
const chosen = new Set<number>();

function rel(src: string): string { return src.startsWith(target) ? src.slice(target.length).replace(/^\\/, "") : src; }

async function cards() {
  const ds = await invoke<Drive[]>("list_drives");
  $("drivecards").innerHTML = ds.map((d) => {
    const used = d.total ? Math.round(((d.total - d.free) / d.total) * 100) : 0;
    return `<button type="button" class="drivecard${d.system ? " sys" : ""}" data-drive="${esc(d.root)}" ${d.system ? `title="The Windows drive — use Organize on its folders"` : ""}>
      <b>${esc(d.root)} ${esc(d.label || (d.kind === "removable" ? "USB drive" : "Drive"))}</b>
      <span>${esc(d.fs)} · ${d.kind}${d.system ? " · Windows" : ""}</span>
      <span class="meter"><i style="width:${used}%"></i></span>
      <span class="mono">${fmtSize(d.total - d.free, false)} of ${fmtSize(d.total, false)} used</span></button>`;
  }).join("");
}

async function scan(root: string) {
  target = root;
  $("drivemeta").innerHTML = "";
  $("drivefoot").innerHTML = "";
  $("drivelist").innerHTML = `<div class="empty"><p>Reading ${esc(root)}… big drives take a little while.</p></div>`;
  try {
    plan = await invoke<DrivePlan>("drive_scan", { root, likePc, atRoot });
    chosen.clear();
    plan.suggestions.forEach((s) => chosen.add(s.id));
    draw();
    history();
  } catch (e) { plan = null; $("drivelist").innerHTML = `<div class="empty"><h2>Can't clean up that</h2><p>${esc(String(e))}</p></div>`; }
}

function draw() {
  if (!plan) return;
  const p = plan;
  $("drivemeta").innerHTML = `<span><b>Before:</b> ${p.folders_scanned.toLocaleString()} folders, ${p.files_seen.toLocaleString()} files looked at</span>
    <span><b>After:</b> ${p.suggestions.length} items into <span class="mono">${esc(p.root)}</span> · ${p.skipped.length} kept as they are · ${p.left_alone} left alone</span>
    <span class="grow"></span>
    <button type="button" class="chip" id="dall">Select all</button><button type="button" class="chip" id="dnone">None</button>
    <button type="button" class="btn" id="dapply" ${chosen.size ? "" : "disabled"}>Clean up ${chosen.size} item${chosen.size === 1 ? "" : "s"}</button>`;
  if (!p.suggestions.length) { $("drivelist").innerHTML = `<div class="empty"><h2>Nothing to sort</h2><p>This drive is already tidy (or only has things Sortwyn leaves alone).</p></div>`; return; }
  const after = `<section class="ogroup"><h3>${ICON.organize}<span>After clean-up</span></h3><div class="aftergrid">${p.after.map(([f, n]) => `<span class="mono">${esc(f)}</span><span class="num">${n}</span>`).join("")}</div></section>`;
  const groups = new Map<string, Suggestion[]>();
  for (const x of p.suggestions) (groups.get(x.folder) ?? groups.set(x.folder, []).get(x.folder)!).push(x);
  let html = after;
  for (const [folder, list] of groups) {
    html += `<section class="ogroup"><h3>${ICON.folder}<span>${esc(folder)}</span><small>${list.length}</small></h3>`;
    for (const x of list) {
      html += `<label class="orow"><input type="checkbox" data-did="${x.id}" ${chosen.has(x.id) ? "checked" : ""} />
        ${badge({ path: x.src, name: x.name, size: x.size, mtime: 0, dir: x.is_folder })}<span class="nm" title="${esc(x.src)}">${esc(x.name)}</span>
        <span class="why" title="${esc(x.src)}">from ${esc(rel(x.src).split("\\").slice(0, -1).join("\\") || "(top)")}</span>
        <span class="conf">${x.is_folder ? "whole folder" : esc(x.reason)}</span><span class="num mono">${fmtSize(x.size, x.is_folder)}</span></label>`;
    }
    html += `</section>`;
  }
  if (p.skipped.length) html += `<section class="ogroup muted"><h3><span>Kept as they are</span><small>${p.skipped.length}</small></h3>${p.skipped.slice(0, 200).map((k) => `<div class="orow"><span class="nm">${esc(k.name)}</span><span class="why">${esc(k.why)}</span></div>`).join("")}</section>`;
  $("drivelist").innerHTML = html;
}

async function apply() {
  if (!plan || !chosen.size) return;
  const items = plan.suggestions.filter((s) => chosen.has(s.id));
  $<HTMLButtonElement>("dapply").disabled = true;
  $("drivefoot").innerHTML = `<span>Moving ${items.length} items…</span>`;
  try {
    const r = await invoke<{ batch: number; moved: number; failed: [string, string][]; tidied: number }>("drive_apply", { root: target, items, atRoot });
    const msg = `${r.moved} item${r.moved === 1 ? "" : "s"} sorted into Sortwyn on this drive${r.tidied ? ` · ${r.tidied} emptied folder${r.tidied === 1 ? "" : "s"} removed` : ""}${r.failed.length ? ` · ${r.failed.length} not moved` : ""}`;
    const keep = `<span class="okmsg">${esc(msg)}</span><button type="button" class="btn ghost" data-dundo="${r.batch}">Undo</button>`;
    await scan(target);
    $("drivefoot").innerHTML = keep;
  } catch (e) { $("drivefoot").innerHTML = `<span class="err">${esc(String(e))}</span>`; }
}

async function history() {
  const bs = await invoke<Batch[]>("drive_history", { root: target }).catch(() => [] as Batch[]);
  const last = bs.find((b) => b.moved > 0);
  if (last && !$("drivefoot").innerHTML) {
    $("drivefoot").innerHTML = `<span>Last clean-up on this drive: ${last.moved} items still sorted</span><button type="button" class="btn ghost" data-dundo="${last.id}">Undo that clean-up</button>`;
  }
}

async function undo(batch: number) {
  try {
    const r = await invoke<{ restored: number; missing: number; failed: number }>("drive_undo", { root: target, batch });
    await scan(target);
    $("drivefoot").innerHTML = `<span class="okmsg">${r.restored} item${r.restored === 1 ? "" : "s"} put back where they were${r.missing ? ` · ${r.missing} no longer there` : ""}</span>`;
  } catch (e) { $("drivefoot").innerHTML = `<span class="err">${esc(String(e))}</span>`; }
}

export function initDrives() {
  $("ic-drives").innerHTML = ICON.drive;
  $("ic-folder2").innerHTML = ICON.folder;
  $("drivecards").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-drive]");
    if (!b) return;
    if (b.classList.contains("sys")) { $("drivelist").innerHTML = `<div class="empty"><h2>That's the Windows drive</h2><p>Use Organize on its folders (Downloads, Desktop…) instead — a whole Windows drive is never cleaned up in one go.</p></div>`; return; }
    scan(b.dataset.drive!);
  });
  $("drivescan").addEventListener("click", () => { const v = $<HTMLInputElement>("drivefolder").value.trim(); if (v) scan(v); });
  $("drivefolder").addEventListener("keydown", (e) => { if (e.key === "Enter") { const v = $<HTMLInputElement>("drivefolder").value.trim(); if (v) scan(v); } });
  $("drivelist").addEventListener("change", (e) => {
    const c = (e.target as HTMLInputElement).closest<HTMLInputElement>("[data-did]");
    if (!c) return;
    if (c.checked) chosen.add(+c.dataset.did!); else chosen.delete(+c.dataset.did!);
    draw();
  });
  document.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const u = t.closest<HTMLElement>("[data-dundo]");
    if (u) { undo(+u.dataset.dundo!); return; }
    if (!plan) return;
    if (t.id === "dall") { plan.suggestions.forEach((s) => chosen.add(s.id)); draw(); }
    else if (t.id === "dnone") { chosen.clear(); draw(); }
    else if (t.id === "dapply") apply();
  });
}

function drawOptions() {
  const learned = layout ? layout.rules.slice(0, 12).map((r) => `<div class="lrule"><span class="mono">${esc(r.kind.replace(/\{y\}|\{ym\}/g, "…"))}</span><span>→</span><span class="mono">${esc(r.target.replace(/\{ym\}/g, "<year-month>").replace(/\{y\}/g, "<year>"))}</span><small>${r.votes} of ${r.of} files</small></div>`).join("") : "";
  $("driveopts").innerHTML = `<div class="seg"><button type="button" data-likepc="1" aria-pressed="${likePc}">Like my PC</button><button type="button" data-likepc="0" aria-pressed="${!likePc}">Sortwyn's layout</button></div>
    <div class="seg"><button type="button" data-atroot="0" aria-pressed="${!atRoot}">Into a Sortwyn folder (D:\\Sortwyn\\…)</button><button type="button" data-atroot="1" aria-pressed="${atRoot}">Straight into the drive (D:\\Documents …)</button></div>
    ${likePc ? `<details class="learned"><summary>${layout ? `Learned from ${layout.files_seen.toLocaleString()} files on this PC: ${layout.rules.length} place${layout.rules.length === 1 ? "" : "s"} of your own` : "Learning where you keep things on this PC…"}</summary>${learned || `<p class="hint">Nothing of your own yet — Sortwyn's layout is used for every kind.</p>`}<button type="button" class="chip" id="relearn">Learn again</button></details>` : ""}`;
}

async function loadLayout(force = false) {
  layout = null; drawOptions();
  layout = await invoke<Layout>("learn_layout", { force }).catch(() => null);
  drawOptions();
}

/** A drive was plugged in: ask how to sort it. Nothing moves until the user reviews and presses Clean up. */
function askDrive(d: Drive, show: (p: string) => void) {
  document.getElementById("driveask")?.remove();
  const w = document.createElement("div");
  w.id = "driveask"; w.className = "obwrap";
  const name = `${d.root} ${d.label || (d.kind === "removable" ? "USB drive" : "Drive")}`;
  w.innerHTML = `<div class="obcard" role="dialog" aria-modal="true" aria-labelledby="datitle">
    <div class="obhead">${ICON.drive}<span>Drive plugged in</span></div>
    <h2 id="datitle">Organize ${esc(name)}?</h2>
    <p>${fmtSize(d.total - d.free, false)} used of ${fmtSize(d.total, false)}. Sortwyn shows you the before and after first — nothing moves until you press <b>Clean up</b>, and the drive keeps its own Undo.</p>
    <div class="dachoices">
      <button type="button" class="tpl" data-da="pc"><b>Like my PC</b><br/><small>Each kind of file where you keep it on this PC</small></button>
      <button type="button" class="tpl" data-da="sortwyn"><b>Sortwyn's layout</b><br/><small>Invoices, Screenshots, Videos, Music …</small></button>
      <button type="button" class="tpl" data-da="self"><b>I'll do it myself</b><br/><small>Open Drives, nothing chosen</small></button>
    </div>
    <div class="seg"><button type="button" data-daroot="0" aria-pressed="${!atRoot}">Into ${esc(d.root)}Sortwyn</button><button type="button" data-daroot="1" aria-pressed="${atRoot}">Straight into ${esc(d.root)}</button></div>
    <label class="obrow"><input type="checkbox" id="danever" /><span class="nm">Don't ask again for this drive</span><span></span></label>
    <div class="obbtns"><span class="grow"></span><button type="button" class="btn ghost" id="danot">Not now</button></div></div>`;
  document.body.appendChild(w);
  const close = async () => {
    if ((document.getElementById("danever") as HTMLInputElement).checked) {
      const s = await invoke<{ drive_never_ask: number[] } & Record<string, unknown>>("get_settings");
      await invoke("set_settings", { settings: { ...s, drive_never_ask: [...new Set([...(s.drive_never_ask ?? []), d.serial])] } });
    }
    w.remove();
  };
  w.addEventListener("click", async (e) => {
    const t = e.target as HTMLElement;
    const r = t.closest<HTMLElement>("[data-daroot]");
    if (r) { atRoot = r.dataset.daroot === "1"; localStorage.setItem("sw.atroot", atRoot ? "1" : "0"); w.querySelectorAll("[data-daroot]").forEach((x) => x.setAttribute("aria-pressed", String(x === r))); return; }
    if (t.closest("#danot")) { await close(); return; }
    const c = t.closest<HTMLElement>("[data-da]");
    if (!c) return;
    await close();
    show("drives");
    cards();
    if (c.dataset.da === "self") { target = d.root; $("drivelist").innerHTML = `<div class="empty"><p>${esc(name)} is ready. Choose the options above and press a drive card to scan it.</p></div>`; return; }
    likePc = c.dataset.da === "pc"; localStorage.setItem("sw.likepc", likePc ? "1" : "0");
    drawOptions();
    if (likePc && !layout) await loadLayout();
    scan(d.root);
  });
}

export function initDrivesExtra(show: (p: string) => void) {
  $("driveopts").addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const lp = t.closest<HTMLElement>("[data-likepc]");
    if (lp) { likePc = lp.dataset.likepc === "1"; localStorage.setItem("sw.likepc", likePc ? "1" : "0"); drawOptions(); if (likePc && !layout) loadLayout(); if (target) scan(target); return; }
    const ar = t.closest<HTMLElement>("[data-atroot]");
    if (ar) { atRoot = ar.dataset.atroot === "1"; localStorage.setItem("sw.atroot", atRoot ? "1" : "0"); drawOptions(); if (target) scan(target); return; }
    if (t.id === "relearn") { loadLayout(true).then(() => { if (target) scan(target); }); }
  });
  listen<Drive>("drive-arrived", (e) => askDrive(e.payload, show));
}

export function enterDrives() { cards(); drawOptions(); if (likePc && !layout) loadLayout(); }
