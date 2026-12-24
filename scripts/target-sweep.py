#!/usr/bin/env python3
"""Remove build output unused for N days from one worktree's cargo target/.

    python3 -I scripts/target-sweep.py <worktree>/target --days 7 [--dry-run]

Cargo 1.100 keeps each unit in its own folder (target/<profile>/build/
<package>/<hash>/, with its fingerprint/ and out/). A unit's last use is
the latest access or change time of its fingerprint files: every build,
fresh or not, reads them. A unit unused for N days goes whole, fingerprint
included, so cargo can only rebuild it, never trust a half-removed one.
Incremental caches (target/<profile>/incremental/<name>/) go by the same
rule. Nothing else is touched: not the uplifted binaries, not other
worktrees, not ~/.cargo.

Cargo's own `cargo clean gc` cleans only ~/.cargo's download caches, and
target/ garbage collection is still nightly-only (December 2026), hence
this. A profile cargo is building in (its .cargo-lock held) is skipped.

Exit codes: 0 done, 2 refused (not a cargo target/, a bad --days).
"""
import argparse
import fcntl
import os
import shutil
import sys
import time


def last_use(path):
    """The latest atime or mtime of the files in `path`. Folders don't
    count: listing one (this script's own walk) changes its times."""
    latest = 0.0
    for dirpath, _, files in os.walk(path):
        for name in files:
            try:
                st = os.lstat(os.path.join(dirpath, name))
            except OSError:
                continue
            latest = max(latest, st.st_atime, st.st_mtime)
    return latest


def size(path):
    total = 0
    for dirpath, _, files in os.walk(path):
        for name in files:
            try:
                total += os.lstat(os.path.join(dirpath, name)).st_blocks * 512
            except OSError:
                pass
    return total


def profiles(target):
    """Profile folders: target/<profile>, and target/<triple>/<profile>."""
    out = []
    for name in sorted(os.listdir(target)):
        p = os.path.join(target, name)
        if os.path.islink(p) or not os.path.isdir(p):
            continue
        if os.path.isdir(os.path.join(p, "build")) or os.path.isdir(os.path.join(p, "incremental")):
            out.append(p)
        else:
            for sub in sorted(os.listdir(p)):
                q = os.path.join(p, sub)
                if not os.path.islink(q) and (os.path.isdir(os.path.join(q, "build")) or os.path.isdir(os.path.join(q, "incremental"))):
                    out.append(q)
    return out


def candidates(profile, cutoff):
    """(kind, path) of units and incremental caches unused since `cutoff`."""
    found = []
    build = os.path.join(profile, "build")
    if os.path.isdir(build):
        for pkg in sorted(os.listdir(build)):
            pdir = os.path.join(build, pkg)
            if os.path.islink(pdir) or not os.path.isdir(pdir):
                continue
            for unit in sorted(os.listdir(pdir)):
                u = os.path.join(pdir, unit)
                fp = os.path.join(u, "fingerprint")
                if os.path.islink(u) or not os.path.isdir(fp):
                    continue
                if last_use(fp) < cutoff:
                    found.append(("unit", u))
    inc = os.path.join(profile, "incremental")
    if os.path.isdir(inc):
        for name in sorted(os.listdir(inc)):
            c = os.path.join(inc, name)
            if not os.path.islink(c) and os.path.isdir(c) and last_use(c) < cutoff:
                found.append(("incremental", c))
    return found


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("target")
    ap.add_argument("--days", type=float, required=True)
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()
    if a.days < 0:
        print("--days can't be negative", file=sys.stderr)
        return 2
    target = os.path.realpath(a.target)
    if os.path.basename(target) != "target" and not os.path.isfile(os.path.join(target, "CACHEDIR.TAG")):
        print(f"refused: {target} isn't a cargo target/ folder", file=sys.stderr)
        return 2
    if not os.path.isfile(os.path.join(target, "CACHEDIR.TAG")):
        print(f"refused: {target} has no CACHEDIR.TAG (not cargo's)", file=sys.stderr)
        return 2
    cutoff = time.time() - a.days * 86400
    freed, units, caches = 0, 0, 0
    for profile in profiles(target):
        rel = os.path.relpath(profile, target)
        lock_path = os.path.join(profile, ".cargo-lock")
        lock = None
        if os.path.exists(lock_path):
            lock = open(lock_path, "a")
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                print(f"{rel}: busy (cargo is building), skipped")
                lock.close()
                continue
        try:
            for kind, path in candidates(profile, cutoff):
                n = size(path)
                freed += n
                if kind == "unit":
                    units += 1
                else:
                    caches += 1
                if not a.dry_run:
                    shutil.rmtree(path, ignore_errors=True)
                    parent = os.path.dirname(path)
                    if kind == "unit" and os.path.isdir(parent) and not os.listdir(parent):
                        os.rmdir(parent)
        finally:
            if lock:
                lock.close()
    verb = "would free" if a.dry_run else "freed"
    print(f"{verb} {freed / 1e9:.2f} GB: {units} units, {caches} incremental caches unused for {a.days:g} days, in {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
