// First run: a five-step tour, then one question — organize Downloads and Desktop automatically?
// "No" works at once; "Yes" unlocks after 30 seconds, so the explanation is read before anything moves.
import { invoke } from "@tauri-apps/api/core";
import { api, esc, ICON, MARK, type Settings } from "./shared";

const STEPS: [string, string, string][] = [
  ["search", "Find any file, instantly", "Type part of a name — or a word inside a PDF or Word file — and Sortwyn finds it on every drive. Filters like <b>ext:pdf</b>, <b>size:&gt;1gb</b> or <b>dm:lastweek</b> narrow it down."],
  ["search", "Search from anywhere", "Press the Quick Search hotkey in any app (shown at the top right of the search box, and in the tray menu). Enter opens a file, the folder arrow opens where it lives. You can choose your own keys in Settings."],
  ["organize", "Tidy with one click — and undo any of it", "<b>Organize</b> suggests a home for every file; nothing moves until you say so. Every move is listed in <b>Timeline</b> with Undo, and a file you put back is never moved again."],
  ["library", "More in the sidebar", "<b>Library</b> gathers every HTML page, PDF and video. <b>Notes</b> keeps logins, cards and to-dos locked to your Windows account. <b>Duplicates</b> and <b>Free space</b> win back room. <b>Drives</b> sorts a messy USB."],
  ["folder", "Right-click any folder", "In Explorer, right-click a folder (Windows 11: <b>Show more options</b>) → <b>Organize with Sortwyn</b>, <b>Search here</b> or <b>Find duplicates here</b>. Press <b>Ctrl+K</b> in Sortwyn to find any option by name."],
];

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

function shell(inner: string) {
  let w = document.getElementById("onboard");
  if (!w) { w = document.createElement("div"); w.id = "onboard"; w.className = "obwrap"; document.body.appendChild(w); }
  w.innerHTML = `<div class="obcard" role="dialog" aria-modal="true" aria-labelledby="obtitle">${inner}</div>`;
  return w;
}

function step(i: number, done: () => void) {
  const [icon, title, body] = STEPS[i];
  shell(`<div class="obhead">${MARK.replace("<svg", '<svg class="obmark"')}<span>Welcome to Sortwyn</span><span class="grow"></span><span class="obcount">${i + 1} / ${STEPS.length}</span></div>
    <div class="obicon">${(ICON as Record<string, string>)[icon] ?? ""}</div>
    <h2 id="obtitle">${esc(title)}</h2><p>${body}</p>
    <div class="obdots">${STEPS.map((_, j) => `<i class="${j === i ? "on" : ""}"></i>`).join("")}</div>
    <div class="obbtns"><button type="button" class="btn ghost" id="obskip">Skip tour</button><span class="grow"></span>
      ${i ? `<button type="button" class="btn ghost" id="obback">Back</button>` : ""}
      <button type="button" class="btn" id="obnext">${i === STEPS.length - 1 ? "Next: one question" : "Next"}</button></div>`);
  $("obnext").focus();
  $("obnext").onclick = () => (i === STEPS.length - 1 ? done() : step(i + 1, done));
  document.getElementById("obback")?.addEventListener("click", () => step(i - 1, done));
  $("obskip").onclick = done;
}

async function question(get: () => Settings, set: (s: Settings) => Promise<void>) {
  const [dl, desk] = await Promise.all([invoke<string>("downloads_dir"), invoke<string>("desktop_dir")]);
  shell(`<div class="obhead">${MARK.replace("<svg", '<svg class="obmark"')}<span>One question</span></div>
    <h2 id="obtitle">Organize your Downloads and Desktop automatically?</h2>
    <p class="obsub">Here is exactly what Sortwyn will do — read it first:</p>
    <ul class="oblist">
      <li>In <b>${esc(dl)}</b> and <b>${esc(desk)}</b> it makes one folder called <b>Sortwyn</b>.</li>
      <li>New and loose files go into sub-folders inside it: <span class="mono">Invoices\\2026</span>, <span class="mono">Screenshots\\2026-12</span>, <span class="mono">WhatsApp</span>, <span class="mono">Videos</span>, <span class="mono">Music</span>, <span class="mono">Software\\Installers</span>, <span class="mono">Archives</span>, <span class="mono">Code</span>, <span class="mono">Other</span> and more.</li>
      <li>Folders there with mixed files get their own sub-folders <i>inside themselves</i> — nothing leaves its folder.</li>
      <li>Never touched: shortcuts, app / website / code folders, photo albums and folders of one kind, hidden and system files — and the folders you pick on the next screen.</li>
      <li>A file is moved only <b>10 minutes</b> after it arrives (change it in Settings → Auto organize).</li>
      <li>Every move is in <b>Timeline</b> with <b>Undo</b>, and a file you put back stays where you put it.</li>
    </ul>
    <div class="obbtns"><button type="button" class="btn ghost" id="obno">No, I'll organize myself</button><span class="grow"></span>
      <button type="button" class="btn" id="obyes" disabled>Yes, organize automatically (30)</button></div>
    <p class="hint">You can switch this on or off at any time in Settings → Auto organize.</p>`);
  $("obno").focus();
  let left = 30;
  const t = window.setInterval(() => {
    left--;
    const b = document.getElementById("obyes") as HTMLButtonElement | null;
    if (!b) { clearInterval(t); return; }
    if (left <= 0) { clearInterval(t); b.disabled = false; b.textContent = "Yes, organize automatically"; }
    else b.textContent = `Yes, organize automatically (${left})`;
  }, 1000);
  $("obno").onclick = async () => { clearInterval(t); await set({ ...get(), onboarded: true }); document.getElementById("onboard")?.remove(); };
  $("obyes").onclick = () => { clearInterval(t); leaveAlone(dl, desk, get, set); };
}

interface Candidate { path: string; name: string; leave: boolean; why: string; files: number }

/** After "Yes": which folders must Sortwyn never touch? Projects, apps and websites come ticked. */
async function leaveAlone(dl: string, desk: string, get: () => Settings, set: (s: Settings) => Promise<void>, onlyList = false) {
  shell(`<div class="obhead">${MARK.replace("<svg", '<svg class="obmark"')}<span>Almost done</span></div>
    <h2 id="obtitle">Folders to leave exactly as they are</h2><p>Looking at your folders…</p>`);
  const list = await invoke<Candidate[]>("leave_candidates", { tops: [dl, desk] }).catch(() => [] as Candidate[]);
  // folders the user already chose to leave alone stay ticked
  const before = new Set((get().auto_exclude ?? []).map((p) => p.toLowerCase()));
  list.forEach((c) => { if (before.has(c.path.toLowerCase())) { c.leave = true; c.why = c.why || "you chose this"; } });
  const extra: string[] = [];
  const draw = () => {
    const rows = list.map((c, i) => `<label class="obrow"><input type="checkbox" data-leave="${i}" ${c.leave ? "checked" : ""} />
      <span class="nm" title="${esc(c.path)}">${esc(c.name)}</span><span class="hint">${c.leave ? esc(c.why) : `${c.files} file${c.files === 1 ? "" : "s"}`}</span></label>`).join("");
    shell(`<div class="obhead">${MARK.replace("<svg", '<svg class="obmark"')}<span>Almost done</span></div>
      <h2 id="obtitle">Folders to leave exactly as they are</h2>
      <p class="obsub">Ticked folders are never touched — nothing inside them moves. Sortwyn has already ticked the ones that look like projects, apps or websites. Untick to let Sortwyn tidy them, tick anything else you want kept as it is.</p>
      <div class="obrows">${rows || `<p class="hint">No folders in Downloads or Desktop.</p>`}${extra.map((p) => `<div class="obrow"><input type="checkbox" checked disabled /><span class="nm">${esc(p)}</span><span class="hint">added by you</span></div>`).join("")}</div>
      <div class="addroot"><input id="obadd" placeholder="Another folder to leave alone, e.g. D:\\Work" aria-label="Another folder to leave alone" spellcheck="false" /><button type="button" class="btn ghost" id="obaddbtn">Add</button></div>
      <div class="obbtns"><span class="hint">${list.filter((c) => c.leave).length + extra.length} folder(s) will be left alone</span><span class="grow"></span><button type="button" class="btn" id="obdone">${onlyList ? "Save" : "Start organizing"}</button></div>`);
    document.querySelectorAll<HTMLInputElement>("[data-leave]").forEach((cb) => cb.addEventListener("change", () => { list[+cb.dataset.leave!].leave = cb.checked; draw(); }));
    $("obaddbtn").onclick = () => { const v = $<HTMLInputElement>("obadd").value.trim().replace(/^"|"$/g, ""); if (v && !extra.includes(v)) extra.push(v); draw(); };
    $("obdone").onclick = async () => {
      const s = get();
      const exclude = [...new Set([...(s.auto_exclude ?? []), ...list.filter((c) => c.leave).map((c) => c.path), ...extra])];
      await set(onlyList
        ? { ...s, auto_exclude: [...new Set([...list.filter((c) => c.leave).map((c) => c.path), ...extra, ...(s.auto_exclude ?? []).filter((p) => !list.some((c) => c.path.toLowerCase() === p.toLowerCase()))])] }
        : { ...s, onboarded: true, auto_enabled: true, auto_folders: [dl, desk], auto_into: "inside", auto_everything: true, auto_inside_folders: true, auto_wait_min: 10, auto_exclude: exclude });
      document.getElementById("onboard")?.remove();
    };
  };
  draw();
}

/** Settings: open the "leave alone" list for Downloads + Desktop again (keeps every other setting). */
export async function pickLeaveAlone(get: () => Settings, set: (s: Settings) => Promise<void>) {
  const [dl, desk] = await Promise.all([invoke<string>("downloads_dir"), invoke<string>("desktop_dir")]);
  leaveAlone(dl, desk, get, set, true);
}

/** Shows the tour + question once (or again from Ctrl+K "Show the welcome tour"). */
export function onboard(get: () => Settings, set: (s: Settings) => Promise<void>) {
  step(0, () => question(get, set));
}

export function openGuide() { invoke("open_guide").catch((e) => api.status().then(() => alert(String(e)))); }
