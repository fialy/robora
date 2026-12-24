#!/usr/bin/env python3
"""The licence notices for the Mac app's bundle (2o).

For each package in the Mac build (the app's normal dependencies on
aarch64-apple-darwin, as `cargo tree -e normal` lists them, so what tests
switch on stays out; details from `cargo metadata`; our own crates left
out):
its name, version, licence, copyright lines and licence text, and for
MPL-2.0 also where its source is. THIRD_PARTY.md (icons, Quiet.md)
comes first.

It stops, and writes nothing, at a licence that isn't on ALLOWED (all
of them fit a GPL-3 app), or at a package whose chosen licence has no
text. Where a package offers a choice, the first of PREFER is used and
named. A package that ships no licence file gets the standard text of
the licence it declares, from scripts/licences/, said so.

The iPhone's page uses the same script: `--root learning_skills_ffi
--target aarch64-apple-ios --third-party ios/THIRD_PARTY.md`.

Usage: scripts/notices.py OUT [--root NAME] [--target TRIPLE] [--third-party FILE] [--metadata FILE --tree FILE]
"""

import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)

# The order a choice is made in. Every one of these is permissive, or
# (MPL-2.0) file-level copyleft, and can go in a GPL-3 app.
PREFER = ["MIT", "Apache-2.0", "BSD-3-Clause", "BSD-2-Clause", "ISC", "Zlib", "Unicode-3.0", "MPL-2.0", "CDLA-Permissive-2.0"]
ALLOWED = set(PREFER)

# How each licence's text is recognised in a package's files.
SIGNS = {
    "MIT": ["Permission is hereby granted, free of charge"],
    "Apache-2.0": ["Apache License", "Version 2.0"],
    "BSD-3-Clause": ["Redistribution and use in source and binary forms", "Neither the name"],
    "BSD-2-Clause": ["Redistribution and use in source and binary forms"],
    "ISC": ["Permission to use, copy, modify, and/or distribute"],
    "Zlib": ["This software is provided 'as-is'"],
    "Unicode-3.0": ["UNICODE LICENSE V3"],
    "MPL-2.0": ["Mozilla Public License", "2.0"],
    "CDLA-Permissive-2.0": ["Community Data License Agreement", "Permissive", "2.0"],
}

# Standard texts for a package that ships none (scripts/licences/).
STANDARD = {"MIT": "MIT.txt", "MPL-2.0": "MPL-2.0.txt"}


class Stop(Exception):
    pass


def terms(expr):
    """The licence expression as a list of AND terms, each a list of
    choices: "(MIT OR Apache-2.0) AND Unicode-3.0" is
    [["MIT", "Apache-2.0"], ["Unicode-3.0"]]. "MIT/Apache-2.0" is an OR."""
    expr = expr.replace("/", " OR ")
    out, depth, cur = [], 0, ""
    for tok in re.findall(r"\(|\)|[^\s()]+", expr):
        if tok == "(":
            depth += 1
        elif tok == ")":
            depth -= 1
        elif tok == "AND" and depth == 0:
            out.append(cur)
            cur = ""
        else:
            cur += " " + tok
    out.append(cur)
    result = []
    for t in out:
        choices = [c.strip() for c in re.split(r"\bOR\b", t.replace("(", " ").replace(")", " "))]
        result.append([c for c in choices if c])
    return result


def choose(expr, shipped=lambda lic: True):
    """The licences used: one from each AND term. Of a term's choices on
    PREFER, the first whose text the package ships (`shipped`), else the
    first of PREFER."""
    if not expr:
        raise Stop("no licence declared")
    used = []
    for choices in terms(expr):
        ok = [p for p in PREFER if p in choices]
        if not ok:
            raise Stop(f"licence {expr!r}: none of {choices} is on the checked list")
        used.append(next((p for p in ok if shipped(p)), ok[0]))
    return used


def licence_files(pkg):
    d = os.path.dirname(pkg["manifest_path"])
    names = sorted(f for f in os.listdir(d) if f.upper().startswith(("LICEN", "COPYING", "NOTICE")))
    files = [os.path.join(d, f) for f in names]
    if pkg.get("license_file"):
        lf = os.path.join(d, pkg["license_file"])
        if lf not in files and os.path.isfile(lf):
            files.append(lf)
    return [f for f in files if os.path.isfile(f)]


def has(text, lic):
    return all(s in text for s in SIGNS[lic]) and not (lic == "BSD-2-Clause" and "Neither the name" in text)


def ships(pkg, lic):
    """The package has `lic`'s text in a file of its own."""
    return any(has(open(f, encoding="utf-8", errors="replace").read(), lic) for f in licence_files(pkg))


def text_for(pkg, lic):
    """(text, from_package) for `lic`: the package's own file, or the
    standard text if it ships none."""
    for f in licence_files(pkg):
        t = open(f, encoding="utf-8", errors="replace").read()
        if has(t, lic):
            return t.strip(), True
    if lic in STANDARD:
        return open(os.path.join(HERE, "licences", STANDARD[lic]), encoding="utf-8").read().strip(), False
    raise Stop(f"{pkg['name']} {pkg['version']}: no {lic} text in the package")


def copyrights(texts, pkg):
    lines = []
    for t in texts:
        for line in t.splitlines():
            s = line.strip()
            # "Copyright (c) 2016 …", "Copyright © …", "Copyright 2015 …":
            # not the licence's own words ("copyright notice", "COPYRIGHT AND …").
            if re.match(r"^Copyright\s*(\(c\)|\(C\)|©|\d{4})", s) and "[yyyy]" not in s and "{yyyy}" not in s and s not in lines:
                lines.append(s)
    if lines:
        return lines
    authors = [re.sub(r"\s*<[^>]*>", "", a).strip() for a in pkg.get("authors") or []]
    return [f"Copyright the {pkg['name']} authors" + (f": {', '.join(authors)}" if authors else "")]


MAC = "aarch64-apple-darwin"


def built(root, target=MAC):
    """(name, version) of each package `cargo tree -e normal` lists."""
    run = subprocess.run(
        ["cargo", "tree", "-p", root, "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}"],
        cwd=REPO, capture_output=True, text=True,
    )
    if run.returncode != 0:
        raise Stop(f"cargo tree failed:\n{run.stderr}")
    return parse_tree(run.stdout)


def parse_tree(text):
    out = set()
    for line in text.splitlines():
        m = re.match(r"^(\S+) v(\S+)", line.strip())
        if m:
            out.add((m.group(1), m.group(2)))
    return out


def packages(meta, root, only=None):
    pk = {p["id"]: p for p in meta["packages"]}
    own = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    start = [i for i in own if pk[i]["name"] == root]
    if not start:
        raise Stop(f"no package {root!r} in this workspace")
    seen, todo = set(), list(start)
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    keep = [pk[i] for i in seen if i not in own and (only is None or (pk[i]["name"], pk[i]["version"]) in only)]
    return sorted(keep, key=lambda p: (p["name"], p["version"]))


def notices(meta, root="learning-skills-app", only=None, third_party=None):
    parts = []
    # A preface that was named has to be there; the repo's own may not be
    # (a checkout without it).
    if third_party and not os.path.isfile(third_party):
        raise Stop(f"no file {third_party}")
    third = third_party or os.path.join(REPO, "THIRD_PARTY.md")
    if os.path.isfile(third):
        parts.append(open(third, encoding="utf-8").read().strip())
    parts.append("# Rust packages\n\nThe packages built into the app, each with its licence (where it offers a choice, the one used here) and its licence text.")
    for p in packages(meta, root, only):
        used = choose(p.get("license"), lambda lic, p=p: ships(p, lic))
        texts = [text_for(p, lic) for lic in used]
        head = [f"## {p['name']} {p['version']}", ""]
        named = " AND ".join(used)
        head.append(f"Licence: {named}" + ("" if named == p["license"] else f" (the package's: {p['license']})"))
        head += copyrights([t for t, _ in texts], p)
        if "MPL-2.0" in used:
            src = p.get("repository") or "its repository isn't named"
            head.append(f"Source: {src}; and https://crates.io/crates/{p['name']}/{p['version']}")
        for (t, own), lic in zip(texts, used):
            head += ["", f"The {lic} text" + ("" if own else " (the standard text: the package ships none)") + ":", "", t]
        parts.append("\n".join(head))
    return "\n\n".join(parts) + "\n"


def main(argv):
    args = list(argv)
    if not args or args[0].startswith("-"):
        print(__doc__.strip().splitlines()[-1], file=sys.stderr)
        return 2
    out = args.pop(0)
    meta_file, tree_file, root, target, third = None, None, "learning-skills-app", MAC, None
    while args:
        a = args.pop(0)
        if a == "--metadata":
            meta_file = args.pop(0)
        elif a == "--tree":
            tree_file = args.pop(0)
        elif a == "--target":
            target = args.pop(0)
        elif a == "--third-party":
            third = args.pop(0)
        elif a == "--root":
            root = args.pop(0)
        else:
            print(f"notices: unknown argument {a}", file=sys.stderr)
            return 2
    if meta_file:
        meta = json.load(open(meta_file))
    else:
        run = subprocess.run(["cargo", "metadata", "--format-version", "1", "--filter-platform", target], cwd=REPO, capture_output=True, text=True)
        if run.returncode != 0:
            print(f"notices: cargo metadata failed:\n{run.stderr}", file=sys.stderr)
            return 1
        meta = json.loads(run.stdout)
    try:
        only = parse_tree(open(tree_file).read()) if tree_file else (None if meta_file else built(root, target))
        text = notices(meta, root, only, third)
    except Stop as e:
        print(f"notices: {e}", file=sys.stderr)
        return 1
    with open(out, "w", encoding="utf-8") as f:
        f.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
