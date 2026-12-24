// Organize (Suggest inbox) and Timeline (history + undo) pages.
import { invoke } from "@tauri-apps/api/core";
import { badge, esc, fmtSize, ICON } from "./shared";

interface Suggestion { id: number; src: string; name: string; size: number; dst_dir: string; folder: string; reason: string; confidence: number; auto: boolean; is_folder: boolean }
interface Skipped { src: string; name: string; why: string }
interface ScanOut { folder: string; root: string; suggestions: Suggestion[]; skipped: Skipped[]; left_alone: number; inner: Suggestion[]; inner_skipped: Skipped[] }
interface ApplyReport { batch: number; moved: number; failed: [string, string][] }
interface Action { id: number; batch: number; ts: number; src: string; dst: string; size: number; status: string; reason: string; error: string | null }
interface BatchOut { id: number; ts: number; mode: string; moved: number; undone: number; failed: number; actions: Action[] }
interface UndoReport { restored: number; missing: number; failed: number; messages: string[] }

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const item = (s: Suggestion) => ({ path: s.src, name: s.name, size: s.size, mtime: 0, dir: s.is_folder });

let scan: ScanOut | null = null;
type Into = "same" | "sortwyn" | "inside";
let into: Into = (localStorage.getItem("sw.into") as Into) ?? "same";
let deep = localStorage.getItem("sw.deep") === "1";
const chosen = new Set<number>();
const chosenIn = new Set<number>(); // inner (mixed folders) suggestions
let showSkipped = false;

function when(ts: number): string {
  const d = new Date(ts * 1000);
  const p = (x: number) => String(x).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** Message in the footer of whichever page is showing (Organize or Timeline). */
function flash(msg: string, kind: "ok" | "err" = "ok") {
  const html = `<span class="${kind === "err" ? "err" : "okmsg"}">${esc(msg)}</span>`;
  const onTimeline = !$("page-timeline").classList.contains("hidden");
  $(onTimeline ? "tlfoot" : "orgfoot").innerHTML = html;
}

// ---------- Organize ----------
// only the newest scan may show its result: a right-click "Organize" starts a scan while the page's
// own first scan (Downloads) is still running, and the slower one must not overwrite the other
let scanSeq = 0;
async function doScan() {
  const seq = ++scanSeq;
  const folder = $<HTMLInputElement>("orgfolder").value.trim();
  $("orglist").innerHTML = `<div class="empty"><p>Looking at the files…</p></div>`;
  try {
    const r = await invoke<ScanOut>("organize_scan", { folder: folder || null, into, deep });
    if (seq !== scanSeq) return;
    scan = r;
    chosen.clear();
    chosenIn.clear();
    scan.suggestions.filter((s) => s.auto).forEach((s) => chosen.add(s.id)); // sure ones pre-ticked
    scan.inner.filter((s) => s.auto).forEach((s) => chosenIn.add(s.id));
    drawPlan();
    $("orgfoot").innerHTML = "";
  } catch (e) {
    if (seq !== scanSeq) return;
    scan = null;
    $("orglist").innerHTML = `<div class="empty"><h2>Can't tidy that folder</h2><p>${esc(String(e))}</p></div>`;
  }
}

function drawPlan() {
  if (!scan) return;
  const s = scan;
  $("orgmeta").innerHTML = `<span>${esc(s.folder)} → <span class="mono">${esc(s.root)}</span></span>
    <span>${s.suggestions.length} to sort · ${s.skipped.length} kept safe · ${s.left_alone} left alone</span>
    <span class="grow"></span>
    <button type="button" class="chip" id="selsure">Only sure ones</button>
    <button type="button" class="chip" id="selall">Select all</button>
    <button type="button" class="chip" id="selnone">None</button>
    <button type="button" class="btn" id="orgapply" ${chosen.size + chosenIn.size ? "" : "disabled"}>Move ${chosen.size + chosenIn.size} file${chosen.size + chosenIn.size === 1 ? "" : "s"}</button>`;
  if (!s.suggestions.length && !s.skipped.length && !s.inner.length) {
    $("orglist").innerHTML = `<div class="empty"><h2>Already tidy</h2><p>Nothing here needs a new home.</p></div>`;
    return;
  }
  const groups = new Map<string, Suggestion[]>();
  for (const x of s.suggestions) (groups.get(x.folder) ?? groups.set(x.folder, []).get(x.folder)!).push(x);
  let html = "";
  for (const [folder, list] of groups) {
    html += `<section class="ogroup"><h3>${ICON.folder}<span>${esc(folder)}</span><small>${list.length}</small></h3>`;
    for (const x of list) {
      html += `<label class="orow"><input type="checkbox" data-sid="${x.id}" ${chosen.has(x.id) ? "checked" : ""} />
        ${badge(item(x))}<span class="nm" title="${esc(x.src)}">${esc(x.name)}</span>
        <span class="why">${esc(x.reason)}</span>
        <span class="conf ${x.auto ? "sure" : ""}" title="${Math.round(x.confidence * 100)}% sure">${x.is_folder ? "whole folder" : x.auto ? "sure" : "suggested"}</span>
        <span class="num mono">${fmtSize(x.size, x.is_folder)}</span></label>`;
    }
    html += `</section>`;
  }
  // mixed folders inside: grouped by "<folder> › <new sub-folder>"
  const rel = (p: string) => { const d = p.slice(0, p.lastIndexOf("\\")); return d.startsWith(s.folder) ? d.slice(s.folder.length).replace(/^\\/, "") : d; };
  const inner = new Map<string, Suggestion[]>();
  for (const x of s.inner) { const k = `${rel(x.src)} › ${x.folder}`; (inner.get(k) ?? inner.set(k, []).get(k)!).push(x); }
  if (inner.size) html += `<h4 class="orgsub">Inside mixed folders — each file stays in its own folder</h4>`;
  for (const [k, list] of inner) {
    html += `<section class="ogroup"><h3>${ICON.folder}<span>${esc(k)}</span><small>${list.length}</small></h3>`;
    for (const x of list) {
      html += `<label class="orow"><input type="checkbox" data-iid="${x.id}" ${chosenIn.has(x.id) ? "checked" : ""} />
        ${badge(item(x))}<span class="nm" title="${esc(x.src)}">${esc(x.name)}</span><span class="why">${esc(x.reason)}</span>
        <span class="conf ${x.auto ? "sure" : ""}">${x.auto ? "sure" : "suggested"}</span><span class="num mono">${fmtSize(x.size, false)}</span></label>`;
    }
    html += `</section>`;
  }
  const allSkipped = [...s.skipped, ...s.inner_skipped];
  if (allSkipped.length) {
    html += `<section class="ogroup muted"><button type="button" class="linkbtn" id="toggleskip">${showSkipped ? "Hide" : "Show"} ${allSkipped.length} kept safe</button>
      ${showSkipped ? allSkipped.map((k) => `<div class="orow"><span class="nm">${esc(k.name)}</span><span class="why">${esc(k.why)}</span></div>`).join("") : ""}</section>`;
  }
  $("orglist").innerHTML = html;
}

async function doApply() {
  if (!scan || !(chosen.size + chosenIn.size)) return;
  const items = scan.suggestions.filter((s) => chosen.has(s.id));
  const innerItems = scan.inner.filter((s) => chosenIn.has(s.id));
  $<HTMLButtonElement>("orgapply").disabled = true;
  try {
    const empty: ApplyReport = { batch: 0, moved: 0, failed: [] };
    const a = items.length ? await invoke<ApplyReport>("organize_apply", { items, root: scan.root }) : empty;
    const b = innerItems.length ? await invoke<ApplyReport>("organize_apply_inside", { items: innerItems, folder: scan.folder }) : empty;
    const r: ApplyReport = { batch: a.batch || b.batch, moved: a.moved + b.moved, failed: [...a.failed, ...b.failed] };
    const failed = r.failed.length ? ` · ${r.failed.length} not moved (${r.failed.map((f) => `${f[0]}: ${f[1]}`).slice(0, 2).join("; ")}${r.failed.length > 2 ? "…" : ""})` : "";
    $("orgfoot").innerHTML = `<span class="okmsg">${r.moved} file${r.moved === 1 ? "" : "s"} organized${esc(failed)}</span>
      ${a.batch ? `<button type="button" class="btn ghost" data-undobatch="${a.batch}">Undo</button>` : ""}${b.batch ? `<button type="button" class="btn ghost" data-undobatch="${b.batch}">Undo inside folders</button>` : ""}`;
    await doScan2();
  } catch (e) { flash(String(e), "err"); }
}

/** Rescan after Apply, keeping the result message. */
async function doScan2() {
  const keep = $("orgfoot").innerHTML;
  await doScan();
  $("orgfoot").innerHTML = keep;
}

// ---------- Timeline ----------
export async function drawTimeline() {
  const q = $<HTMLInputElement>("wherego").value.trim();
  let html = "";
  try {
    if (q.length >= 2) {
      const acts = await invoke<Action[]>("where_did_it_go", { text: q });
      html = acts.length ? `<section class="ogroup"><h3>${ICON.search}<span>Moved files matching “${esc(q)}”</span></h3>${acts.map(actRow).join("")}</section>`
        : `<div class="empty"><p>Sortwyn has not moved a file matching “${esc(q)}”.</p></div>`;
    } else {
      const bs = await invoke<BatchOut[]>("timeline", { limit: 50 });
      html = bs.length ? bs.map((b) => `<section class="ogroup"><h3>${ICON.timeline}<span>${when(b.ts)} · ${esc(b.mode === "suggest" ? "You applied suggestions" : b.mode)}</span>
          <small>${b.moved} moved${b.undone ? ` · ${b.undone} undone` : ""}${b.failed ? ` · ${b.failed} not moved` : ""}</small>
          ${b.moved ? `<button type="button" class="btn ghost" data-undobatch="${b.id}">Undo all</button>` : ""}</h3>
          ${b.actions.map(actRow).join("")}</section>`).join("")
        : `<div class="empty"><h2>Nothing moved yet</h2><p>Everything Sortwyn moves shows up here, with Undo.</p></div>`;
    }
  } catch (e) { html = `<div class="empty"><p>${esc(String(e))}</p></div>`; }
  $("tllist").innerHTML = html;
}

function actRow(a: Action): string {
  const name = a.src.split("\\").pop() ?? a.src;
  const status = a.status === "done" ? "" : a.status === "undone" ? `<span class="conf">undone</span>` : `<span class="conf bad" title="${esc(a.error ?? "")}">not moved</span>`;
  return `<div class="orow"><span class="nm" title="${esc(a.src)}">${esc(name)}</span>
    <span class="why mono" title="from ${esc(a.src)}">→ ${esc(a.dst)}</span>${status}
    ${a.status === "done" ? `<button type="button" class="btn ghost" data-undoact="${a.id}">Undo</button>` : `<span class="why">${esc(a.error ?? "")}</span>`}</div>`;
}

async function undo(kind: "batch" | "act", id: number) {
  try {
    const r = await invoke<UndoReport>(kind === "batch" ? "undo_batch" : "undo_action", { id });
    const extra = [r.missing ? `${r.missing} no longer there` : "", r.failed ? `${r.failed} could not be restored` : ""].filter(Boolean).join(" · ");
    flash(`${r.restored} file${r.restored === 1 ? "" : "s"} put back${extra ? " · " + extra : ""}${r.messages.length ? " — " + r.messages[0] : ""}`, r.failed ? "err" : "ok");
  } catch (e) { flash(String(e), "err"); }
  await drawTimeline();
  if (scan) await doScan2();
}

export function initOrganize() {
  $("ic-organize").innerHTML = ICON.organize;
  $("ic-timeline").innerHTML = ICON.timeline;
  $("ic-folder").innerHTML = ICON.folder;
  $("ic-search4").innerHTML = ICON.search;
  $("orgscan").addEventListener("click", doScan);
  const setDeep = (v: boolean) => { deep = v; localStorage.setItem("sw.deep", v ? "1" : "0"); $("orgdeep").setAttribute("aria-pressed", String(v)); };
  setDeep(deep);
  $("orgdeep").addEventListener("click", () => { setDeep(!deep); doScan(); });
  const setInto = (v: Into) => {
    into = v;
    localStorage.setItem("sw.into", v);
    document.querySelectorAll<HTMLButtonElement>("[data-into]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.into === v)));
  };
  setInto(into);
  document.querySelectorAll<HTMLButtonElement>("[data-into]").forEach((b) => b.addEventListener("click", () => { setInto(b.dataset.into as Into); doScan(); }));
  $("orgfolder").addEventListener("keydown", (e) => { if (e.key === "Enter") doScan(); });
  $("orglist").addEventListener("change", (e) => {
    const ic = (e.target as HTMLInputElement).closest<HTMLInputElement>("[data-iid]");
    if (ic) { if (ic.checked) chosenIn.add(+ic.dataset.iid!); else chosenIn.delete(+ic.dataset.iid!); drawPlan(); return; }
    const c = (e.target as HTMLInputElement).closest<HTMLInputElement>("[data-sid]");
    if (!c) return;
    if (c.checked) chosen.add(+c.dataset.sid!); else chosen.delete(+c.dataset.sid!);
    drawPlan();
  });
  document.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const ub = t.closest<HTMLElement>("[data-undobatch]");
    if (ub) { undo("batch", +ub.dataset.undobatch!); return; }
    const ua = t.closest<HTMLElement>("[data-undoact]");
    if (ua) { undo("act", +ua.dataset.undoact!); return; }
    if (!scan) return;
    if (t.id === "selall") { scan.suggestions.forEach((s) => chosen.add(s.id)); scan.inner.forEach((s) => chosenIn.add(s.id)); drawPlan(); }
    else if (t.id === "selnone") { chosen.clear(); chosenIn.clear(); drawPlan(); }
    else if (t.id === "selsure") { chosen.clear(); chosenIn.clear(); scan.suggestions.filter((s) => s.auto).forEach((s) => chosen.add(s.id)); scan.inner.filter((s) => s.auto).forEach((s) => chosenIn.add(s.id)); drawPlan(); }
    else if (t.id === "orgapply") doApply();
    else if (t.id === "toggleskip") { showSkipped = !showSkipped; drawPlan(); }
  });
  let tt = 0;
  $("wherego").addEventListener("input", () => { clearTimeout(tt); tt = window.setTimeout(drawTimeline, 150); });
}

/** Explorer right-click: "Organize with Sortwyn" on a folder. */
export function organizeFolder(path: string) { $<HTMLInputElement>("orgfolder").value = path; doScan(); }

export async function enterOrganize() {
  if (!scan) await doScan();
}
