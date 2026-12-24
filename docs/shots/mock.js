// Stand-in for the desktop shell, used only to take README screenshots of the real UI
// with made-up files. Never shipped in the app.
(() => {
  const now = Math.floor(Date.now() / 1000), day = 86400;
  const U = "C:\\Users\\alex";
  const f = (path, size, ago, extra) => ({ path, name: path.split("\\").pop(), size, mtime: (now - ago * day + 11644473600) * 1e7, dir: false, ...extra });
  const items = [
    f(U + "\\Documents\\Invoices\\2026\\Invoice_Northwind_Nov.pdf", 182_311, 2, { inside: true, snippet: "Northwind Traders · Invoice 1042 · Total due 1,240.00" }),
    f(U + "\\Downloads\\Sortwyn\\Invoices\\Invoice_Contoso_Oct.pdf", 96_402, 21),
    f(U + "\\Downloads\\Sortwyn\\Invoices\\1.pdf", 240_118, 33, { inside: true, snippet: "…payment received for invoice 0987 from Fabrikam…" }),
    f(U + "\\Desktop\\Sortwyn\\Spreadsheets\\invoice-tracker.xlsx", 41_920, 4),
    f(U + "\\Documents\\Work\\Templates\\invoice_template.docx", 28_160, 120),
    f("D:\\Backup 2024\\Accounts\\invoices_2024.zip", 18_442_811, 290),
    f(U + "\\Pictures\\Screenshots\\invoice portal 2026-12-03.png", 512_330, 20),
    f(U + "\\Documents\\Invoices\\2025\\Invoice_Adatum_Mar.pdf", 133_007, 280),
    f(U + "\\Downloads\\Sortwyn\\Invoices\\receipt_and_invoice_scan.pdf", 1_204_552, 45, { inside: true, snippet: "Scanned · Invoice no. 5531 · Tailspin Toys" }),
    f(U + "\\OneDrive\\Shared\\Q4 invoice summary.pptx", 2_840_221, 9),
    f(U + "\\Documents\\Invoices\\2025\\Invoice_Fabrikam_Jul.pdf", 141_220, 160),
    f(U + "\\Downloads\\Sortwyn\\Invoices\\invoice-electricity-dec.pdf", 88_310, 6),
    f(U + "\\Documents\\Taxes\\2025\\invoices-total.xlsx", 52_118, 110, { inside: true, snippet: "Sum of all invoices 2025 · 48,210.50" }),
    f(U + "\\Pictures\\Screenshots\\invoice-approved.png", 301_442, 12),
    f(U + "\\Documents\\Invoices\\2026\\Invoice_Litware_Dec.pdf", 120_904, 1),
    f("D:\\Backup 2024\\Accounts\\invoice_old_format.doc", 64_512, 400),
    f(U + "\\Desktop\\Sortwyn\\Documents\\how-to-send-invoices.txt", 2_310, 30),
    f(U + "\\Documents\\Work\\Clients\\Northwind\\invoice-terms.pdf", 77_120, 75),
  ];
  const settings = { theme: "dark", density: "compact", quick_position: "top", quick_last: null, hotkey: "auto", content_roots: [], auto_enabled: true,
    auto_folders: [], auto_into: "inside", auto_wait_min: 10, auto_everything: true, auto_inside_folders: true, auto_exclude: [], onboarded: true,
    folder_views: true, explorer_menu: true, start_with_windows: true };
  const sug = (id, name, size, folder, reason, confidence = 0.95, is_folder = false) =>
    ({ id, src: U + "\\Downloads\\" + name, name, size, dst_dir: U + "\\Downloads\\Sortwyn\\" + folder, folder, reason, confidence, auto: confidence >= 0.85, is_folder });
  const scan = { folder: U + "\\Downloads", root: U + "\\Downloads\\Sortwyn", left_alone: 3, inner: [], inner_skipped: [],
    skipped: [{ src: U + "\\Downloads\\report-draft.docx", name: "report-draft.docx", why: "changed in the last 10 minutes" }],
    suggestions: [
      sug(1, "Invoice_Northwind_Nov.pdf", 182_311, "Invoices", "invoice in the name"),
      sug(2, "Invoice_Contoso_Oct.pdf", 96_402, "Invoices", "invoice in the name"),
      sug(3, "Screenshot 2026-12-19 101422.png", 402_118, "Screenshots", "screenshot name"),
      sug(4, "Screenshot 2026-12-20 184501.png", 388_920, "Screenshots", "screenshot name"),
      sug(5, "IMG-20261211-WA0007.jpg", 210_552, "WhatsApp\\Images", "WhatsApp file name"),
      sug(6, "VID-20261214-WA0002.mp4", 18_204_331, "WhatsApp\\Video", "WhatsApp file name"),
      sug(7, "setup-photo-editor-4.2.exe", 88_402_100, "Software", "installer", 0.9),
      sug(8, "Holiday.Trip.2025.1080p.mkv", 2_104_552_118, "Movies", "movie name with year", 0.88),
      sug(9, "budget-2027.xlsx", 44_120, "Spreadsheets", "spreadsheet", 0.8),
      sug(10, "lecture-notes-week3.pdf", 1_920_331, "Study", "found inside: lecture, assignment", 0.8),
      sug(11, "song-demo-final.mp3", 6_402_118, "Music", "audio", 0.9),
      sug(12, "project-photos.zip", 74_330_118, "Archives", "archive", 0.85),
    ] };
  const usb = { root: "E:\\", label: "KINGSTON", fs: "exFAT", kind: "removable", total: 64e9, free: 21.4e9, system: false, serial: 0x5A1C33 };
  const drives = [{ root: "C:\\", label: "Windows", fs: "NTFS", kind: "fixed", total: 512e9, free: 141e9, system: true, serial: 1 }, usb];
  const dupe = (id, size, paths) => ({ id, size, sure: true, files: paths.map((p, i) => ({ path: p, mtime: now - (40 + i * 30) * day, keep: i === 0 })) });
  const dupes = { files_seen: 48_211, wasted: 4_135_947_347, skipped_cloud: 12, groups: [
    dupe(1, 2_104_552_118, [U + "\\Videos\\Holiday Trip 2025.mkv", "D:\\Backup 2024\\Videos\\Holiday Trip 2025.mkv"]),
    dupe(2, 1_204_552_118, [U + "\\Downloads\\Sortwyn\\Software\\office-setup.iso", U + "\\Desktop\\office-setup (2).iso"]),
    dupe(3, 402_118_331, [U + "\\Music\\Live Session.flac", "D:\\Backup 2024\\Music\\Live Session.flac", U + "\\Downloads\\Live Session.flac"]),
    dupe(4, 18_204_331, [U + "\\Pictures\\WhatsApp\\VID-20261214-WA0002.mp4", U + "\\Downloads\\Sortwyn\\WhatsApp\\Video\\VID-20261214-WA0002.mp4"]),
    dupe(5, 4_402_118, [U + "\\Documents\\Contracts\\lease-2026-signed.pdf", U + "\\Desktop\\lease-2026-signed.pdf"]),
  ] };
  const responses = {
    get_settings: settings, set_settings: null, app_version: "0.1.0",
    status: { mode: "service", items: 1_406_212, volumes: ["C:", "D:"], hotkey: "Ctrl+Shift+Space", content: "1,284 documents read", content_roots: [] },
    search: (a) => ({ total: 214, approx: false, ms: 6.4, items, mode: "service", error: null, inside: 3 }),
    downloads_dir: U + "\\Downloads", desktop_dir: U + "\\Desktop",
    organize_scan: scan, list_drives: drives, dupes_default_roots: [U, "D:\\"], dupes_scan: dupes,
    learned_layout: { rules: [{ kind: "Invoices", target: "Documents\\Invoices\\{y}", votes: 41, of: 44 }, { kind: "Screenshots", target: "Pictures\\Screenshots", votes: 120, of: 122 }], files_seen: 9_210, learned_at: now - 3600 },
    learn_layout: null, drive_history: [], timeline: [], views_list: [], library: { cards: [], hidden_noise: 0, mode: "html", collections: [], favs: 0 },
    notes_list: [], thumb: "", leave_candidates: [],
  };
  const cbs = {};
  let n = 1;
  window.__shot = { emit: (event, payload) => Object.values(cbs).forEach((c) => c.event === event && window[`_${c.id}`]?.({ event, id: 0, payload })) };
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
    transformCallback: (cb) => { const id = n++; window[`_${id}`] = cb; return id; },
    convertFileSrc: (p) => p,
    invoke: async (cmd, args) => {
      if (cmd === "plugin:event|listen") { cbs[args.handler] = { event: args.event, id: args.handler }; return args.handler; }
      if (cmd.startsWith("plugin:")) return null;
      const r = responses[cmd];
      return typeof r === "function" ? r(args) : r === undefined ? null : JSON.parse(JSON.stringify(r));
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
})();
