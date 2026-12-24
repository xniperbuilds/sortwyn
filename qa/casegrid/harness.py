"""casegrid harness for Sortwyn's organizer (Suggest -> Apply -> Undo) through the real CLI.

Every case builds its own folder under _TestLab, uses its own journal (the real Timeline is never
touched), runs `sortwyn organize ... --apply` and checks:
  I1  no file content lost, duplicated or overwritten (multiset of hashes unchanged)
  I2  the target moved if and only if it should have (sure kind, settled, visible, free, writable)
  I3  undo restores the exact layout (relative path -> hash)
  I4  a second apply moves nothing new and loses nothing
  I5  the CLI never panics
Usage: python -I harness.py <sortwyn.exe> <grid.json> [case ids...]
Results: results.json next to the grid; record them with casegrid.py set, then casegrid.py report.
"""
import ctypes
import hashlib
import json
import os
import subprocess
import sys
import time

# where the throw-away case folders go. Not %TEMP% (Sortwyn never organizes Temp) and not inside a
# code project (project folders are kept as they are): either would make every move case fail.
LAB = os.environ.get("SORTWYN_QA_LAB") or os.path.join(os.path.expanduser("~"), "SortwynQA")
STEMS = {"invoice_pdf": ("Invoice_KE_Jan", "pdf"), "screenshot": ("Screenshot 2026-03-04 101010", "png"),
         "unknown_ext": ("notes", "xyz"), "shortcut_lnk": ("App", "lnk")}
k32 = ctypes.windll.kernel32
k32.SetFileAttributesW.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32]


def lp(p):
    """Long-path form so the harness itself is never the thing that fails at 260 chars."""
    return p if p.startswith("\\\\?\\") else "\\\\?\\" + p


def tree(root):
    out = {}
    for d, _, fs in os.walk(lp(root)):
        for f in fs:
            if f.startswith("journal.db"):
                continue  # the test's own history file, not user data
            full = os.path.join(d, f)
            with open(full, "rb") as h:
                out[os.path.relpath(full, lp(root))] = hashlib.sha256(h.read()).hexdigest()
    return out


def run(exe, args):
    r = subprocess.run([exe] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    return r.returncode, (r.stdout or "") + (r.stderr or "")


def write(path, data, age_days):
    os.makedirs(os.path.dirname(lp(path)), exist_ok=True)
    with open(lp(path), "wb") as h:
        h.write(data)
    t = time.time() - age_days * 86400
    os.utime(lp(path), (t, t))


def case(exe, cid, v, stamp):
    base = os.path.join(LAB, "%s_c%02d" % (stamp, cid))
    src = os.path.join(base, "src")
    dest_root = src if v["dest"] == "inside_folder" else os.path.join(base, "dest")
    os.makedirs(lp(dest_root), exist_ok=True)
    journal = os.path.join(base, "journal.db")
    stem, ext = STEMS[v["kind"]]
    if v["name_shape"] == "urdu_unicode":
        stem += " رسید جنوری"
    elif v["name_shape"] == "very_long":
        stem += "_" + "x" * 180
    name = "%s.%s" % (stem, ext)
    target = os.path.join(src, name)
    age = 2 if v["age"] == "settled" else 0
    write(target, os.urandom(2048) + name.encode("utf-8"), age)
    os.makedirs(lp(os.path.join(src, "Old")), exist_ok=True)  # R1: a folder that was already empty
    notes = []

    # where would it go? (dry run with the target alone)
    code, out = run(exe, ["organize", src, "--into", dest_root, "--journal", journal])
    dest_folder = None
    cur = None
    for line in out.splitlines():
        if line and not line.startswith(" ") and not line.startswith("--") and "  (" in line:
            cur = line.split("  (")[0]
        elif line.strip() == name[:200].strip() or line.strip() == name:
            dest_folder = cur
    if v["collision"] == "same_name_at_destination" and dest_folder:
        write(os.path.join(dest_root, dest_folder, name), b"OTHER FILE WITH THE SAME NAME" + os.urandom(64), 5)
        notes.append("collision file at %s" % dest_folder)
    if v["neighbours"] == "300_other_files":
        for i in range(300):
            write(os.path.join(src, "Screenshot 2026-01-%02d 10%04d.png" % (i % 28 + 1, i)), os.urandom(256) + bytes([i % 256]), 3)
    if v["attr"] == "hidden":
        k32.SetFileAttributesW(lp(target), 0x2)
    elif v["attr"] == "readonly":
        k32.SetFileAttributesW(lp(target), 0x1)
    before = tree(base)
    # lock first: icacls "W" also denies SYNCHRONIZE, so nothing can open the file after the deny
    lock = open(lp(target), "rb") if v["in_use"] == "locked_by_other_app" else None
    denied = False
    if v["dest_access"] == "write_denied":
        subprocess.run(["icacls", dest_root, "/deny", "*S-1-1-0:(OI)(CI)(W,D,DC)"], capture_output=True)
        denied = True

    try:
        code, out = run(exe, ["organize", src, "--into", dest_root, "--journal", journal, "--apply"])
    finally:
        # the deny is only for the move itself; take it off before looking (and before any undo)
        if denied:
            subprocess.run(["icacls", dest_root, "/remove:d", "*S-1-1-0"], capture_output=True)
            denied = False
        if lock:
            lock.close()
    fails = []
    if "panicked" in out:
        fails.append("I5 CLI panicked: " + out[-300:])
    after = tree(base)
    if sorted(before.values()) != sorted(after.values()):
        fails.append("I1 contents changed: lost %d, new %d" % (len(set(before.values()) - set(after.values())), len(set(after.values()) - set(before.values()))))
    th = before.get(os.path.relpath(lp(target), lp(base)))
    still_there = os.path.relpath(lp(target), lp(base)) in after
    # unknown types now have a place too (Other\EXT); shortcuts never move
    should_move = (v["kind"] in ("invoice_pdf", "screenshot", "unknown_ext") and v["age"] == "settled" and v["attr"] != "hidden"
                   and v["in_use"] == "free" and v["dest_access"] == "writable")
    if should_move and still_there:
        fails.append("I2 target should have moved but did not")
    if not should_move and not still_there:
        fails.append("I2 target moved but should not have")
    if th and th not in after.values():
        fails.append("I1 target content gone")
    batch = None
    for line in out.splitlines():
        if line.startswith("APPLIED batch"):
            batch = line.split()[2].rstrip(":")
    moved_line = next((l for l in out.splitlines() if l.startswith("APPLIED")), out.strip().splitlines()[-1] if out.strip() else "")

    if v["action"] == "apply_then_undo" and batch:
        if denied:
            subprocess.run(["icacls", dest_root, "/remove:d", "*S-1-1-0"], capture_output=True)
            denied = False
        code2, out2 = run(exe, ["undo", batch, "--journal", journal])
        if "panicked" in out2:
            fails.append("I5 undo panicked")
        back = tree(base)
        if back != before:
            missing = [k for k in before if k not in back]
            extra = [k for k in back if k not in before]
            fails.append("I3 undo did not restore the layout (missing %d, extra %d)" % (len(missing), len(extra)))
        if not os.path.isdir(lp(os.path.join(src, "Old"))):
            fails.append("R1 pre-existing empty folder 'Old' was removed")
        moved_line += " | " + out2.strip().splitlines()[-1]
    elif v["action"] == "apply_twice":
        code2, out2 = run(exe, ["organize", src, "--into", dest_root, "--journal", journal, "--apply"])
        again = tree(base)
        if sorted(again.values()) != sorted(before.values()):
            fails.append("I4 second apply changed contents")
        moved_line += " | 2nd: " + next((l for l in out2.splitlines() if l.startswith("APPLIED")), "?")
    if not os.path.isdir(lp(os.path.join(src, "Old"))):
        fails.append("R1 pre-existing empty folder 'Old' was removed")
    if denied:
        subprocess.run(["icacls", dest_root, "/remove:d", "*S-1-1-0"], capture_output=True)
    ev = "harness case %d: %s · should_move=%s · %s%s" % (cid, json.dumps(v, ensure_ascii=False), should_move, moved_line[:220], (" · " + "; ".join(notes)) if notes else "")
    return fails, ev


def main():
    exe, grid_path = sys.argv[1], sys.argv[2]
    only = set(int(x) for x in sys.argv[3:])
    grid = json.load(open(grid_path, encoding="utf-8"))
    stamp = time.strftime("%H%M%S")
    results = []
    for c in grid["cases"]:
        if c["kind"] != "grid" or (only and c["id"] not in only):
            continue
        try:
            fails, ev = case(exe, c["id"], c["values"], stamp)
        except Exception as e:  # the harness itself broke: not a verdict on Sortwyn
            import traceback
            fails, ev = ["HARNESS ERROR %r at %s" % (e, traceback.format_exc().strip().splitlines()[-3].strip())], "harness error"
        results.append({"id": c["id"], "fails": fails, "evidence": ev})
        print("case %2d %s %s" % (c["id"], "FAILED" if fails else "ok    ", "; ".join(fails)))
    json.dump(results, open(os.path.join(os.path.dirname(grid_path), "results.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
