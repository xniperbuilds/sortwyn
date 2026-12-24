// Notes page: encrypted notes with templates, checklists, copy boards, file notes.
import { invoke } from "@tauri-apps/api/core";
import { api, esc, ICON } from "./shared";

interface Field { label: string; value: string; secret: boolean }
export interface Note { id: number; kind: string; title: string; body: string; fields: Field[]; tags: string[]; pinned: boolean; color: string; path: string | null; expires: number | null; created: number; updated: number }

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const f = (label: string, secret = false): Field => ({ label, value: "", secret });
// [kind, name, fields, body hint]
const TEMPLATES: [string, string, Field[], string][] = [
  ["free", "Note", [], "Write anything…"],
  ["checklist", "Checklist", [], "One item per line. Click an item to tick it."],
  ["temp", "Temporary note", [], "Deletes itself after 24 hours — for codes, OTPs, one-time links."],
  ["accounts", "Accounts list", [], "One account per line: email  password  notes (tab or | between)"],
  ["copyboard", "Copy board", [], "Rows of values, columns split by tab or |. Click a cell to copy it."],
  ["login", "Login", [f("Website"), f("Username"), f("Password", true), f("2FA backup", true)], ""],
  ["card", "Card", [f("Name on card"), f("Number", true), f("Expiry"), f("CVV", true)], ""],
  ["bank", "Bank account", [f("Bank"), f("Account title"), f("Account / IBAN", true), f("Branch")], ""],
  ["wifi", "Wi-Fi", [f("Network"), f("Password", true)], ""],
  ["licence", "Software licence", [f("Product"), f("Key", true), f("Email"), f("Bought on")], ""],
  ["identity", "ID / document", [f("Type"), f("Number", true), f("Issued"), f("Expires")], ""],
  ["server", "Server / hosting", [f("Host"), f("User"), f("Password", true), f("Port")], ""],
  ["crypto", "Crypto wallet", [f("Wallet"), f("Address"), f("Recovery phrase", true)], ""],
  ["apikey", "API key", [f("Service"), f("Key", true), f("Notes")], ""],
];
const tpl = (k: string) => TEMPLATES.find((t) => t[0] === k) ?? TEMPLATES[0];

let notes: Note[] = [];
let cur: Note | null = null;
let filter = "all";
const shown = new Set<string>(); // revealed secret fields "id:i"
let dirty = false;
let saveTimer = 0;

export async function loadNotes() { notes = await invoke<Note[]>("notes_list").catch(() => []); }

function rowsOf(body: string): string[][] { return body.split(/\r?\n/).filter((l) => l.trim()).map((l) => l.split(/\t|\s\|\s|\|/).map((c) => c.trim())); }

function drawList() {
  const q = $<HTMLInputElement>("noteq").value.trim().toLowerCase();
  let list = notes;
  if (filter === "pinned") list = list.filter((n) => n.pinned);
  else if (filter === "files") list = list.filter((n) => n.path);
  else if (filter !== "all") list = list.filter((n) => n.kind === filter || n.tags.includes(filter));
  if (q) list = list.filter((n) => (n.title + " " + n.body + " " + n.tags.join(" ") + " " + (n.path ?? "") + " " + n.fields.filter((x) => !x.secret).map((x) => x.label + " " + x.value).join(" ")).toLowerCase().includes(q));
  const tags = [...new Set(notes.flatMap((n) => n.tags))].slice(0, 12);
  $("notefilters").innerHTML = [["all", "All"], ["pinned", "Pinned"], ["files", "On files"], ...tags.map((t) => [t, "#" + t])].map(([v, l]) => `<button type="button" class="chip" data-nfilter="${esc(v)}" aria-pressed="${filter === v}">${esc(l)}</button>`).join("");
  $("notelist").innerHTML = list.length ? list.map((n) => `<button type="button" class="noteitem${cur?.id === n.id ? " on" : ""}" data-nid="${n.id}">
      <b>${n.pinned ? "📌 " : ""}${esc(n.title || tpl(n.kind)[1])}</b>
      <span>${esc(tpl(n.kind)[1])}${n.path ? " · 📝 " + esc(n.path.slice(n.path.lastIndexOf("\\") + 1)) : ""}${n.expires ? " · deletes " + new Date(n.expires * 1000).toLocaleString() : ""}</span>
      ${n.body && !["accounts", "copyboard"].includes(n.kind) ? `<small>${esc(n.body.slice(0, 90))}</small>` : ""}</button>`).join("")
    : `<div class="empty"><p>${notes.length ? "No note matches." : "No notes yet — pick a template on the right."}</p></div>`;
}

function drawEditor() {
  const ed = $("noteedit");
  if (!cur) {
    ed.innerHTML = `<div class="notenew"><h3>New note</h3><div class="tplgrid">${TEMPLATES.map(([k, n]) => `<button type="button" class="tpl" data-ntpl="${k}">${esc(n)}</button>`).join("")}</div>
      <p class="hint">Notes are locked with your Windows account (DPAPI) and never leave this PC.</p>
      <div class="noteio"><button type="button" class="btn ghost" id="noteexport">Export all (readable JSON)</button></div></div>`;
    return;
  }
  const n = cur;
  const t = tpl(n.kind);
  let bodyView = "";
  if (n.kind === "checklist") {
    bodyView = `<div class="checklist">${n.body.split(/\r?\n/).filter((l) => l.trim()).map((l, i) => { const done = /^\[x\]/i.test(l.trim()); return `<label class="checkrow"><input type="checkbox" data-ncheck="${i}" ${done ? "checked" : ""}/><span class="${done ? "done" : ""}">${esc(l.trim().replace(/^\[( |x)\]\s*/i, ""))}</span></label>`; }).join("")}</div>`;
  } else if (n.kind === "copyboard" || n.kind === "accounts") {
    const rows = rowsOf(n.body);
    bodyView = rows.length ? `<div class="copyboard">${rows.map((r, ri) => `<div class="cbrow" data-cbrow="${ri}">${r.map((c, ci) => `<button type="button" class="cbcell" data-cbcopy="${ri}:${ci}" title="Copy">${esc(n.kind === "accounts" && ci === 1 ? "••••••" : c)}</button>`).join("")}</div>`).join("")}</div>` : "";
  }
  ed.innerHTML = `<div class="notehead">
      <input id="ntitle" class="ntitle" value="${esc(n.title)}" placeholder="${esc(t[1])} title" aria-label="Note title" maxlength="200" />
      <button type="button" class="iconbtn" id="npin" aria-pressed="${n.pinned}" title="${n.pinned ? "Unpin" : "Pin to top"}" aria-label="${n.pinned ? "Unpin" : "Pin to top"}">📌</button>
      <button type="button" class="iconbtn" id="ndel" title="Delete note" aria-label="Delete note">🗑</button>
    </div>
    <div class="notemeta"><span class="tag">${esc(t[1])}</span>${n.expires ? `<span class="hint">Deletes itself ${new Date(n.expires * 1000).toLocaleString()}</span>` : ""}<span class="hint" id="nsaved">${n.id ? "Saved" : "Not saved yet"}</span></div>
    ${n.fields.length ? `<div class="nfields">${n.fields.map((x, i) => `<label class="nfield"><span>${esc(x.label)}</span>
        <input data-nfield="${i}" type="${x.secret && !shown.has(`${n.id}:${i}`) ? "password" : "text"}" value="${esc(x.value)}" autocomplete="off" spellcheck="false" aria-label="${esc(x.label)}" />
        ${x.secret ? `<button type="button" class="iconbtn" data-nshow="${i}" title="Show / hide" aria-label="Show or hide ${esc(x.label)}">👁</button>` : `<span></span>`}
        <button type="button" class="iconbtn" data-ncopy="${i}" title="Copy" aria-label="Copy ${esc(x.label)}">⧉</button></label>`).join("")}</div>` : ""}
    ${bodyView}
    <textarea id="nbody" class="nbody" placeholder="${esc(t[3] || "Notes…")}" aria-label="Note text" spellcheck="${!["accounts", "copyboard"].includes(n.kind)}">${esc(n.body)}</textarea>
    <div class="nextra">
      <label class="sbar"><input id="ntags" value="${esc(n.tags.join(", "))}" placeholder="tags, comma separated" aria-label="Tags" /></label>
      <label class="sbar"><input id="npath" value="${esc(n.path ?? "")}" placeholder="About a file or folder? Paste its path" aria-label="File or folder this note is about" spellcheck="false" /></label>
      ${n.path ? `<button type="button" class="btn ghost" id="nreveal">${ICON.folder}<span>Show</span></button>` : ""}
    </div>`;
}

function pick(n: Note | null) { flush(); cur = n ? structuredClone(n) : null; drawEditor(); drawList(); }

function readEditor() {
  if (!cur) return;
  cur.title = $<HTMLInputElement>("ntitle")?.value ?? cur.title;
  cur.body = $<HTMLTextAreaElement>("nbody")?.value ?? cur.body;
  cur.tags = ($<HTMLInputElement>("ntags")?.value ?? "").split(",").map((x) => x.trim()).filter(Boolean);
  const p = ($<HTMLInputElement>("npath")?.value ?? "").trim().replace(/^"|"$/g, "");
  cur.path = p || null;
  document.querySelectorAll<HTMLInputElement>("[data-nfield]").forEach((i) => { cur!.fields[+i.dataset.nfield!].value = i.value; });
}

async function save() {
  if (!cur) return;
  readEditor();
  if (!cur.id && !cur.title.trim() && !cur.body.trim() && cur.fields.every((x) => !x.value)) return; // empty new note: nothing to keep
  try {
    const s = await invoke<Note>("notes_save", { note: cur });
    const i = notes.findIndex((x) => x.id === s.id);
    if (i >= 0) notes[i] = s; else notes.unshift(s);
    const firstSave = !cur.id;
    cur.id = s.id; cur.created = s.created; cur.updated = s.updated; cur.expires = s.expires;
    dirty = false;
    window.dispatchEvent(new Event("notes-changed"));
    const el = document.getElementById("nsaved"); if (el) el.textContent = "Saved";
    drawList();
    if (firstSave) drawEditor();
  } catch (e) { const el = document.getElementById("nsaved"); if (el) el.textContent = String(e); }
}
function flush() { if (dirty) { clearTimeout(saveTimer); save(); } }
function changed() { dirty = true; const el = document.getElementById("nsaved"); if (el) el.textContent = "Saving…"; clearTimeout(saveTimer); saveTimer = window.setTimeout(save, 600); }

async function copy(text: string, el?: HTMLElement) {
  try { await navigator.clipboard.writeText(text); el?.classList.add("copied"); setTimeout(() => el?.classList.remove("copied"), 900); } catch { /* clipboard refused */ }
}

export function newNote(kind: string, body = "", path: string | null = null) {
  const t = tpl(kind);
  pick({ id: 0, kind: t[0], title: "", body, fields: structuredClone(t[2]), tags: [], pinned: false, color: "", path, expires: null, created: 0, updated: 0 });
  if (body) changed();
}

export function initNotes() {
  $("ic-notes").innerHTML = ICON.notes;
  $("noteq").addEventListener("input", drawList);
  $("notenewbtn").addEventListener("click", () => pick(null));
  $("notefilters").addEventListener("click", (e) => { const b = (e.target as HTMLElement).closest<HTMLElement>("[data-nfilter]"); if (b) { filter = b.dataset.nfilter!; drawList(); } });
  $("notelist").addEventListener("click", (e) => { const b = (e.target as HTMLElement).closest<HTMLElement>("[data-nid]"); if (b) pick(notes.find((n) => n.id === +b.dataset.nid!) ?? null); });
  const ed = $("noteedit");
  ed.addEventListener("input", (e) => { if ((e.target as HTMLElement).matches("#ntitle, #nbody, #ntags, #npath, [data-nfield]")) changed(); });
  ed.addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.dataset.ncheck !== undefined && cur) {
      readEditor();
      const lines = cur.body.split(/\r?\n/).filter((l) => l.trim());
      const i = +t.dataset.ncheck;
      lines[i] = (t.checked ? "[x] " : "[ ] ") + lines[i].trim().replace(/^\[( |x)\]\s*/i, "");
      cur.body = lines.join("\n"); drawEditor(); changed();
    }
  });
  ed.addEventListener("click", async (e) => {
    const t = e.target as HTMLElement;
    const tp = t.closest<HTMLElement>("[data-ntpl]");
    if (tp) { newNote(tp.dataset.ntpl!); $<HTMLInputElement>("ntitle")?.focus(); return; }
    if (t.id === "noteexport") { const p = await invoke<string>("notes_export").catch((x) => String(x)); t.insertAdjacentHTML("afterend", `<p class="hint">Saved to ${esc(p)} — it is readable, keep it safe.</p>`); return; }
    if (!cur) return;
    if (t.closest("#npin")) { readEditor(); cur.pinned = !cur.pinned; drawEditor(); changed(); return; }
    if (t.closest("#ndel")) {
      if (!cur.id) { pick(null); return; }
      if (!window.confirm(`Delete “${cur.title || "this note"}” for good?`)) return;
      await invoke("notes_delete", { id: cur.id });
      notes = notes.filter((n) => n.id !== cur!.id); dirty = false; window.dispatchEvent(new Event("notes-changed")); cur = null; drawEditor(); drawList(); return;
    }
    if (t.closest("#nreveal") && cur.path) { api.reveal(cur.path).catch(() => {}); return; }
    const sh = t.closest<HTMLElement>("[data-nshow]");
    if (sh) { readEditor(); const k = `${cur.id}:${sh.dataset.nshow}`; if (shown.has(k)) shown.delete(k); else shown.add(k); drawEditor(); return; }
    const cp = t.closest<HTMLElement>("[data-ncopy]");
    if (cp) { readEditor(); copy(cur.fields[+cp.dataset.ncopy!].value, cp); return; }
    const cb = t.closest<HTMLElement>("[data-cbcopy]");
    if (cb) {
      const [r, c] = cb.dataset.cbcopy!.split(":").map(Number);
      copy(rowsOf(cur.body)[r][c] ?? "", cb);
      cb.classList.add("used"); cb.closest(".cbrow")?.classList.add("dim");
    }
  });
  window.addEventListener("blur", flush);
}

export async function enterNotes() { await loadNotes(); drawList(); if (!cur) drawEditor(); }
