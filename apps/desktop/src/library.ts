// Libraries page: every HTML page (PDFs, videos …) on one page; favourites + in-app folders.
import { invoke } from "@tauri-apps/api/core";
import { api, badge, esc, fmtDate, fmtSize, folderOf, ICON } from "./shared";

interface Card { path: string; name: string; title: string; size: number; mtime: number; fav: boolean; cols: string[] }
interface LibOut { cards: Card[]; hidden_noise: number; mode: string; collections: [string, number][]; favs: number }

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const KINDS: [string, string][] = [["html", "HTML"], ["pdf", "PDFs"], ["office", "Office"], ["video", "Videos"], ["music", "Music"], ["fonts", "Fonts"], ["apps", "Apps"], ["scripts", "Scripts"]];
let kind = "html";
let showAll = false;
let view = "all"; // "all" | "fav" | "col:<name>"
let data: LibOut | null = null;

async function load() {
  if (data?.mode !== "building") $("libgrid").innerHTML = `<div class="empty"><p>Gathering…</p></div>`;
  try {
    data = await invoke<LibOut>("library", { kind, all: showAll });
    draw();
    // the index is still being built: look again shortly, while this page is open
    if (data.mode === "building") setTimeout(() => { if (!$("page-library").classList.contains("hidden")) load(); }, 3000);
  }
  catch (e) { $("libgrid").innerHTML = `<div class="empty"><h2>Can't load</h2><p>${esc(String(e))}</p></div>`; }
}

function side() {
  if (!data) return;
  const item = (v: string, label: string, n: number, extra = "") => `<button type="button" class="libnav" data-lview="${esc(v)}" aria-pressed="${view === v}">${label}<small>${n}</small>${extra}</button>`;
  $("libside").innerHTML = item("all", "Everything", data.cards.length) + item("fav", "★ Favourites", data.cards.filter((c) => c.fav).length)
    + `<div class="libhead">My folders</div>` + data.collections.map(([n, c]) => item(`col:${n}`, esc(n), c)).join("")
    + `<div class="addroot"><input id="libnewcol" placeholder="New folder…" aria-label="New library folder name" maxlength="60" /><button type="button" class="btn ghost" id="libaddcol">Add</button></div>`
    + (view.startsWith("col:") ? `<div class="libcolact"><button type="button" class="chip" id="librename">Rename</button><button type="button" class="chip" id="libdelcol">Delete folder</button></div><p class="hint">Deleting a folder here never deletes the files.</p>` : "");
}

function draw() {
  if (!data) return;
  side();
  const f = $<HTMLInputElement>("libq").value.trim().toLowerCase();
  let cards = data.cards;
  if (view === "fav") cards = cards.filter((c) => c.fav);
  else if (view.startsWith("col:")) { const n = view.slice(4); cards = cards.filter((c) => c.cols.includes(n)); }
  if (f) cards = cards.filter((c) => (c.title + " " + c.path).toLowerCase().includes(f));
  const cols = data.collections.map(([n]) => n);
  $("libmeta").innerHTML = `<span>${cards.length.toLocaleString()} shown${data.hidden_noise ? ` · ${data.hidden_noise} in app/cache/help folders hidden` : ""}${data.mode === "building" ? " · still building the index…" : ""}</span><span class="grow"></span>
    <button type="button" class="chip" id="libnoise" aria-pressed="${showAll}">${showAll ? "Hide app & cache folders" : "Show everything"}</button>`;
  if (!cards.length && data.mode === "building") { $("libgrid").innerHTML = `<div class="empty"><p>Looking through your folders for the first time… this page fills in by itself.</p></div>`; return; }
  if (!cards.length) {
    $("libgrid").innerHTML = `<div class="empty"><h2>${view === "fav" ? "No favourites yet" : view.startsWith("col:") ? "This folder is empty" : "Nothing here"}</h2><p>${view === "all" ? "No files of this kind in your folders." : "Use ★ or “Add to folder” on any card."}</p></div>`;
    return;
  }
  $("libgrid").innerHTML = cards.slice(0, 600).map((c) => `<article class="libcard" data-lpath="${esc(c.path)}">
    <div class="libtop">${badge({ path: c.path, name: c.name, size: c.size, mtime: c.mtime, dir: false })}<b title="${esc(c.title || c.name)}">${esc(c.title || c.name)}</b>
      <button type="button" class="iconbtn star" data-lfav="${c.fav ? 0 : 1}" aria-pressed="${c.fav}" title="${c.fav ? "Remove from favourites" : "Add to favourites"}" aria-label="${c.fav ? "Remove from favourites" : "Add to favourites"}">${c.fav ? "★" : "☆"}</button></div>
    ${c.title ? `<div class="libname mono" title="${esc(c.name)}">${esc(c.name)}</div>` : ""}
    <div class="libdir" title="${esc(folderOf(c.path))}">${esc(folderOf(c.path))}</div>
    <div class="libfoot"><span class="mono">${fmtDate(c.mtime).slice(0, 10)} · ${fmtSize(c.size, false)}</span>${c.cols.map((n) => `<span class="tag">${esc(n)}</span>`).join("")}</div>
    <div class="libact"><button type="button" class="btn" data-lopen>${kind === "html" ? "▶ Run" : "Open"}</button><button type="button" class="btn ghost" data-lreveal>${ICON.folder}<span>Folder</span></button>
      <select data-lcol aria-label="Add to a folder"><option value="">Add to folder…</option>${cols.map((n) => `<option value="${esc(n)}">${c.cols.includes(n) ? "✓ " : ""}${esc(n)}</option>`).join("")}<option value="__new">+ New folder…</option></select></div>
  </article>`).join("") + (cards.length > 600 ? `<p class="hint">Showing the newest 600 — type above to narrow down.</p>` : "");
}

// changes are applied to the loaded list in place (no reload: keeps the scroll position)
async function collection(action: string, name: string, extra: Record<string, string> = {}) {
  try {
    const cols = await invoke<[string, number][]>("lib_collection", { action, name, ...extra });
    if (data) {
      data.collections = cols;
      for (const c of data.cards) {
        if (action === "delete") c.cols = c.cols.filter((x) => x !== name);
        if (action === "rename") c.cols = c.cols.map((x) => (x === name ? extra.newName : x));
        if (c.path === extra.path && action === "add" && !c.cols.includes(name)) c.cols.push(name);
        if (c.path === extra.path && action === "remove") c.cols = c.cols.filter((x) => x !== name);
      }
    }
    return true;
  }
  catch (e) { $("libmeta").insertAdjacentHTML("beforeend", `<span class="err">${esc(String(e))}</span>`); return false; }
}

export function initLibrary() {
  $("ic-library").innerHTML = ICON.library;
  $("libkinds").innerHTML = KINDS.map(([k, l]) => `<button type="button" data-lkind="${k}" aria-pressed="${k === kind}">${l}</button>`).join("");
  $("libkinds").addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-lkind]");
    if (!b) return;
    kind = b.dataset.lkind!;
    $("libkinds").querySelectorAll("[data-lkind]").forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
    load();
  });
  $("libq").addEventListener("input", draw);
  $("libside").addEventListener("click", async (e) => {
    const t = e.target as HTMLElement;
    const v = t.closest<HTMLElement>("[data-lview]");
    if (v) { view = v.dataset.lview!; draw(); return; }
    if (t.id === "libaddcol") { const n = $<HTMLInputElement>("libnewcol").value.trim(); if (n && await collection("create", n)) { view = `col:${n}`; draw(); } }
    if (t.id === "libdelcol" && view.startsWith("col:")) { if (await collection("delete", view.slice(4))) { view = "all"; draw(); } }
    if (t.id === "librename" && view.startsWith("col:")) {
      const nn = window.prompt("New name for this folder", view.slice(4))?.trim();
      if (nn && await collection("rename", view.slice(4), { newName: nn })) { view = `col:${nn}`; draw(); }
    }
  });
  $("libside").addEventListener("keydown", (e) => { if ((e.target as HTMLElement).id === "libnewcol" && e.key === "Enter") $("libaddcol").click(); });
  $("libgrid").addEventListener("click", async (e) => {
    const t = e.target as HTMLElement;
    const card = t.closest<HTMLElement>("[data-lpath]");
    if (!card) return;
    const path = card.dataset.lpath!;
    if (t.closest("[data-lopen]")) api.open(path).catch(() => {});
    else if (t.closest("[data-lreveal]")) api.reveal(path).catch(() => {});
    else if (t.closest("[data-lfav]")) {
      const on = t.closest<HTMLElement>("[data-lfav]")!.dataset.lfav === "1";
      await invoke("lib_fav", { path, on });
      const c = data?.cards.find((x) => x.path === path);
      if (c) c.fav = on;
      draw();
    }
  });
  $("libgrid").addEventListener("dblclick", (e) => {
    const card = (e.target as HTMLElement).closest<HTMLElement>("[data-lpath]");
    if (card && !(e.target as HTMLElement).closest("button,select")) api.open(card.dataset.lpath!).catch(() => {});
  });
  $("libgrid").addEventListener("change", async (e) => {
    const s = e.target as HTMLSelectElement;
    if (!s.matches("[data-lcol]")) return;
    const path = s.closest<HTMLElement>("[data-lpath]")!.dataset.lpath!;
    let name = s.value;
    if (name === "__new") name = window.prompt("Name of the new folder")?.trim() ?? "";
    if (!name) { s.value = ""; return; }
    const inIt = data?.cards.find((c) => c.path === path)?.cols.includes(name);
    await collection(inIt ? "remove" : "add", name, { path });
    draw();
  });
  document.addEventListener("click", (e) => { if ((e.target as HTMLElement).id === "libnoise") { showAll = !showAll; load(); } });
}

export function enterLibrary() { load(); }
