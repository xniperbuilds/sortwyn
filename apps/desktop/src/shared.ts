// Shared by the main window and the Quick Search box.
import { invoke } from "@tauri-apps/api/core";

export interface Item { path: string; name: string; size: number; mtime: number; dir: boolean; inside?: boolean; snippet?: string }
export interface SearchOut { total: number; approx: boolean; ms: number; items: Item[]; mode: "service" | "local" | "building"; error: string | null; inside: number }
export interface Status { mode: "service" | "local" | "building"; items: number; volumes: string[]; hotkey: string | null; content: string; content_roots: string[] }
export interface Settings { theme: string; density: string; quick_position: string; quick_last: [number, number] | null; hotkey: string; content_roots: string[]; auto_enabled: boolean; auto_folders: string[]; auto_into: string; auto_wait_min: number; auto_everything: boolean; auto_inside_folders: boolean; auto_exclude: string[]; onboarded: boolean; folder_views: boolean; explorer_menu: boolean; start_with_windows: boolean }

/** Snippet with the search words highlighted (escaped first, so file text can't inject HTML). */
export function highlight(snippet: string, query: string): string {
  let html = esc(snippet);
  const words = query.toLowerCase().split(/\s+/).filter((w) => w && !w.includes(":") && !w.startsWith("!") && w.length >= 2);
  for (const w of words) {
    const re = new RegExp(`(${esc(w).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi");
    html = html.replace(re, "<mark>$1</mark>");
  }
  return html;
}

export const INSIDE_TAG = `<span class="inside" title="The words were found inside this file">inside</span>`;

export const api = {
  search: (q: string, limit: number, sort = "name", desc = false) => invoke<SearchOut>("search", { q, limit, sort, desc }),
  status: () => invoke<Status>("status"),
  open: (path: string) => invoke<void>("open_path", { path }),
  reveal: (path: string) => invoke<void>("show_in_folder", { path }),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<Settings>("set_settings", { settings }),
  hideQuick: () => invoke<void>("hide_quick"),
  openMainWith: (q: string) => invoke<void>("open_main_with", { q }),
  previewQuick: () => invoke<void>("preview_quick"),
};

export function applyLook(s: Settings) {
  const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  const theme = s.theme === "system" ? (dark ? "dark" : "light") : s.theme;
  document.documentElement.dataset.theme = theme;
  document.documentElement.dataset.density = s.density;
}

export function fmtSize(n: number, dir: boolean): string {
  if (dir) return "—";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let f = n, i = 0;
  while (f >= 1024 && i < u.length - 1) { f /= 1024; i++; }
  return i === 0 ? `${n} B` : `${f.toFixed(f < 10 ? 1 : 0)} ${u[i]}`;
}

const FT_EPOCH = 116444736000000000;
export function fmtDate(ft: number): string {
  if (!ft) return "";
  const d = new Date((ft - FT_EPOCH) / 10000);
  if (isNaN(d.getTime())) return "";
  const p = (x: number) => String(x).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function folderOf(path: string): string {
  const i = path.lastIndexOf("\\");
  return i > 0 ? path.slice(0, i) : path;
}

const KIND: [RegExp, string][] = [
  [/^(pdf)$/, "#c2410c"],
  [/^(docx?|odt|rtf|txt|md)$/, "#1d4ed8"],
  [/^(xlsx?|csv|ods)$/, "#15803d"],
  [/^(pptx?|odp)$/, "#b45309"],
  [/^(jpe?g|png|gif|webp|heic|bmp|svg|ico)$/, "#127c74"],
  [/^(mp4|mkv|mov|avi|webm)$/, "#9d174d"],
  [/^(mp3|wav|flac|m4a|ogg)$/, "#0e7490"],
  [/^(zip|rar|7z|tar|gz)$/, "#57534e"],
  [/^(exe|msi|bat|cmd|ps1)$/, "#334155"],
  [/^(html?|css|js|ts|json|py|rs)$/, "#4d7c0f"],
];

/** Small coloured extension tag (no icon font, no network). */
export function badge(it: Item): string {
  if (it.dir) return `<span class="badge" style="background:#0b3b3c" aria-hidden="true">DIR</span>`;
  const dot = it.name.lastIndexOf(".");
  const ext = dot > 0 ? it.name.slice(dot + 1).toLowerCase() : "";
  const color = KIND.find(([re]) => re.test(ext))?.[1] ?? "#64748b";
  return `<span class="badge" style="background:${color}" aria-hidden="true">${esc(ext.slice(0, 4) || "file")}</span>`;
}

export function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]!));
}

export const MARK = `<svg viewBox="0 0 64 64" aria-hidden="true"><rect x="6" y="44" width="11" height="11" rx="2.8" fill="#5FD3C4"/><rect x="20" y="44" width="11" height="11" rx="2.8" fill="#5FD3C4"/><rect x="20" y="30" width="11" height="11" rx="2.8" fill="#127C74"/><rect x="34" y="44" width="11" height="11" rx="2.8" fill="#5FD3C4"/><rect x="34" y="30" width="11" height="11" rx="2.8" fill="#127C74"/><rect x="34" y="16" width="11" height="11" rx="2.8" fill="#127C74"/><rect x="48" y="44" width="11" height="11" rx="2.8" fill="#F5A524"/><rect x="49" y="6" width="9" height="9" rx="2.4" fill="#F5A524" fill-opacity=".35" transform="rotate(22 53.5 10.5)"/></svg>`;

export const ICON = {
  search: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>`,
  settings: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h10M18 7h2M4 17h4M12 17h8"/><circle cx="16" cy="7" r="2"/><circle cx="10" cy="17" r="2"/></svg>`,
  panel: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg>`,
  folderArrow: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v3"/><path d="M3 7v10a2 2 0 0 0 2 2h7"/><path d="M15 19h6M18 16l3 3-3 3"/></svg>`,
  organize: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="14" width="5" height="6" rx="1"/><rect x="10" y="9" width="5" height="11" rx="1"/><rect x="17" y="4" width="4" height="16" rx="1"/></svg>`,
  timeline: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3 2"/></svg>`,
  notes: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 3h10l4 4v14H5z"/><path d="M15 3v4h4M9 12h6M9 16h4"/></svg>`,
  space: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-9-9v9z"/><path d="M15 3.5A9 9 0 0 1 20.5 9H15z"/></svg>`,
  library: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 4h4v16H4zM10 4h4v16h-4z"/><path d="M16.5 5.2l3.8-1 3.2 15.5-3.8.9z" transform="translate(-2.5 0)"/></svg>`,
  dupes: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/></svg>`,
  drive: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M5 13l2-8h10l2 8M7 16.5h.01"/></svg>`,
  folder: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>`,
  bolt: `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M13 3 4 14h7l-1 7 9-11h-7z"/></svg>`,
};
