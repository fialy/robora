#!/usr/bin/env python3
"""Tests for scripts/notices.py, on a made-up tree of packages in a
temporary folder (no cargo, no network).

Usage: python3 scripts/test_notices.py
"""

import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import notices  # noqa: E402

MIT = "Copyright (c) 2020 Ada\n\nPermission is hereby granted, free of charge, to any person ..."
APACHE = "Apache License\nVersion 2.0, January 2004\n\nTERMS AND CONDITIONS\n... as indicated by a\ncopyright notice that is included in or attached to the work ...\nCOPYRIGHT AND PERMISSION NOTICE"
MPL = "Mozilla Public License Version 2.0\n..."
MPL_SHA256 = "3f3d9e0024b1921b067d6f7f88deb4a60cbe7a78e76c64e3f1d7fc3b779b9d04"
GPL = "GNU GENERAL PUBLIC LICENSE\nVersion 3"


class Tree:
    """Packages in a temporary folder, and their `cargo metadata`."""

    def __init__(self):
        self.dir = tempfile.TemporaryDirectory()
        self.packages, self.nodes = [], []
        self.add("app", "0.1.0", None, {}, own=True)

    def add(self, name, version, licence, files, own=False, kind=None, authors=(), repository=None):
        d = os.path.join(self.dir.name, f"{name}-{version}")
        os.makedirs(d)
        for f, text in files.items():
            open(os.path.join(d, f), "w").write(text)
        pid = f"{name} {version}"
        self.packages.append({"id": pid, "name": name, "version": version, "license": licence, "manifest_path": os.path.join(d, "Cargo.toml"), "authors": list(authors), "repository": repository})
        self.nodes.append({"id": pid, "deps": []})
        if not own:
            self.nodes[0]["deps"].append({"pkg": pid, "dep_kinds": [{"kind": kind, "target": None}]})
        return pid

    def meta(self):
        return {"packages": self.packages, "workspace_members": ["app 0.1.0"], "resolve": {"nodes": self.nodes}}

    def run(self, only=None):
        return notices.notices(self.meta(), "app", only)


class Notices(unittest.TestCase):
    def test_a_choice_names_the_one_used_and_its_text(self):
        t = Tree()
        t.add("dual", "1.0.0", "MIT OR Apache-2.0", {"LICENSE-MIT": MIT, "LICENSE-APACHE": APACHE})
        out = t.run()
        self.assertIn("## dual 1.0.0\n\nLicence: MIT (the package's: MIT OR Apache-2.0)\nCopyright (c) 2020 Ada", out)
        self.assertIn("The MIT text:\n\n" + MIT, out)
        self.assertNotIn("Apache License", out.split("## dual")[1])

    def test_a_shipped_choice_wins_over_a_standard_text(self):
        t = Tree()
        t.add("apacheonly", "1.0.0", "MIT/Apache-2.0", {"LICENSE": APACHE})
        out = t.run()
        self.assertIn("Licence: Apache-2.0", out)
        self.assertNotIn("standard text", out)

    def test_no_file_gets_the_standard_mit_text_said_so(self):
        t = Tree()
        t.add("bare", "2.0.0", "MIT", {}, authors=["Bo <bo@example.org>"])
        out = t.run()
        self.assertIn("Copyright the bare authors: Bo\n", out)
        self.assertNotIn("bo@example.org", out)
        self.assertIn("The MIT text (the standard text: the package ships none):", out)
        self.assertIn("Permission is hereby granted", out.split("## bare")[1])

    def test_no_file_gets_the_standard_mpl_text_and_its_source(self):
        # uniffi ships no licence file.
        t = Tree()
        t.add("uniffi", "0.29.5", "MPL-2.0", {}, repository="https://github.com/mozilla/uniffi-rs")
        out = t.run()
        part = out.split("## uniffi")[1]
        self.assertIn("The MPL-2.0 text (the standard text: the package ships none):", part)
        self.assertIn("Mozilla Public License Version 2.0", part)
        self.assertIn('Exhibit B - "Incompatible With Secondary Licenses" Notice', part)
        self.assertIn("Source: https://github.com/mozilla/uniffi-rs; and https://crates.io/crates/uniffi/0.29.5", part)

    def test_the_standard_mpl_text_is_mozillas_own(self):
        # mozilla.org/media/MPL/2.0/index.txt, with Unix line endings.
        import hashlib
        data = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "licences", "MPL-2.0.txt"), "rb").read()
        self.assertEqual(hashlib.sha256(data).hexdigest(), MPL_SHA256)

    def test_a_licence_off_the_list_stops_it(self):
        t = Tree()
        t.add("copyleft", "1.0.0", "GPL-3.0-only", {"COPYING": GPL})
        with self.assertRaisesRegex(notices.Stop, "GPL-3.0-only"):
            t.run()

    def test_no_text_for_a_licence_without_a_standard_one_stops_it(self):
        t = Tree()
        t.add("apache", "1.0.0", "Apache-2.0", {})
        with self.assertRaisesRegex(notices.Stop, "apache 1.0.0: no Apache-2.0 text"):
            t.run()

    def test_no_licence_declared_stops_it(self):
        t = Tree()
        t.add("nothing", "1.0.0", None, {})
        with self.assertRaises(notices.Stop):
            t.run()

    def test_mpl_says_where_its_source_is(self):
        t = Tree()
        t.add("opt", "0.2.0", "MPL-2.0", {"LICENSE.txt": MPL}, repository="https://example.org/opt.git")
        self.assertIn("Source: https://example.org/opt.git; and https://crates.io/crates/opt/0.2.0", t.run())

    def test_and_needs_every_text(self):
        t = Tree()
        t.add("both", "1.0.0", "Apache-2.0 AND ISC", {"LICENSE": APACHE + "\n\nPermission to use, copy, modify, and/or distribute ..."})
        out = t.run()
        self.assertIn("Licence: Apache-2.0 AND ISC\n", out)
        self.assertIn("The Apache-2.0 text:", out)
        self.assertIn("The ISC text:", out)

    def test_the_licence_s_own_words_are_no_copyright_line(self):
        t = Tree()
        t.add("apache", "1.0.0", "Apache-2.0", {"LICENSE": APACHE})
        out = t.run()
        self.assertNotIn("\ncopyright notice that", out.split("The Apache-2.0 text")[0])
        self.assertIn("Copyright the apache authors\n", out)

    def test_only_what_the_build_has(self):
        t = Tree()
        t.add("built", "1.0.0", "MIT", {"LICENSE": MIT})
        t.add("testonly", "1.0.0", "MIT", {"LICENSE": MIT})
        t.add("devdep", "1.0.0", "MIT", {"LICENSE": MIT}, kind="dev")
        out = t.run(only=notices.parse_tree("app v0.1.0 (/x)\nbuilt v1.0.0\n"))
        self.assertIn("## built 1.0.0", out)
        self.assertNotIn("testonly", out)
        self.assertNotIn("devdep", out)
        self.assertNotIn("## app ", out, "our own crates aren't listed")

    def test_parentheses_and_slashes(self):
        self.assertEqual(notices.terms("(MIT OR Apache-2.0) AND Unicode-3.0"), [["MIT", "Apache-2.0"], ["Unicode-3.0"]])
        self.assertEqual(notices.choose("Apache-2.0 / MIT"), ["MIT"])
        self.assertEqual(notices.choose("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), ["MIT"])
        self.assertEqual(notices.choose("Unlicense OR MIT"), ["MIT"])

    def test_the_command_writes_nothing_when_it_stops(self):
        t = Tree()
        t.add("copyleft", "1.0.0", "GPL-3.0-only", {"COPYING": GPL})
        meta = os.path.join(t.dir.name, "meta.json")
        tree = os.path.join(t.dir.name, "tree.txt")
        out = os.path.join(t.dir.name, "out.txt")
        json.dump(t.meta(), open(meta, "w"))
        open(tree, "w").write("copyleft v1.0.0\n")
        self.assertEqual(notices.main([out, "--metadata", meta, "--tree", tree, "--root", "app"]), 1)
        self.assertFalse(os.path.exists(out))

    def test_another_preface_and_target(self):
        # The iPhone's page: its own preface, and its own target.
        t = Tree()
        pre = os.path.join(t.dir.name, "ios.md")
        open(pre, "w").write("# The iPhone's third-party material\n")
        out = notices.notices(t.meta(), "app", None, third_party=pre)
        self.assertTrue(out.startswith("# The iPhone's third-party material"), out[:60])
        self.assertNotIn("Lucide", out)
        seen = []
        real = notices.subprocess.run

        def fake_run(args, **kw):
            seen.append(args)
            class R:
                returncode = 0
                stdout = json.dumps(t.meta()) if args[1] == "metadata" else "x v1.0.0\n"
                stderr = ""
            return R()

        notices.subprocess.run = fake_run
        try:
            out_file = os.path.join(t.dir.name, "o.txt")
            self.assertEqual(notices.main([out_file, "--root", "app", "--target", "aarch64-apple-ios", "--third-party", pre]), 0)
        finally:
            notices.subprocess.run = real
        self.assertTrue(any(a[1] == "metadata" and a[a.index("--filter-platform") + 1] == "aarch64-apple-ios" for a in seen), seen)
        self.assertTrue(any(a[1] == "tree" and a[a.index("--target") + 1] == "aarch64-apple-ios" for a in seen), seen)
        self.assertTrue(open(out_file).read().startswith("# The iPhone's"))

    def test_a_named_preface_that_is_missing_stops_it(self):
        # A typo in the phone's build line mustn't ship it without Quiet.md.
        t = Tree()
        missing = os.path.join(t.dir.name, "ios", "THIRD_PARTY.md")
        with self.assertRaisesRegex(notices.Stop, "THIRD_PARTY.md"):
            notices.notices(t.meta(), "app", None, third_party=missing)
        meta = os.path.join(t.dir.name, "meta.json")
        tree = os.path.join(t.dir.name, "tree.txt")
        out = os.path.join(t.dir.name, "out.txt")
        json.dump(t.meta(), open(meta, "w"))
        open(tree, "w").write("")
        self.assertEqual(notices.main([out, "--metadata", meta, "--tree", tree, "--root", "app", "--third-party", missing]), 1)
        self.assertFalse(os.path.exists(out))

    def test_the_mac_is_the_default_target(self):
        seen = []
        real = notices.subprocess.run
        t = Tree()

        def fake_run(args, **kw):
            seen.append(args)
            class R:
                returncode = 0
                stdout = json.dumps(t.meta()) if args[1] == "metadata" else ""
                stderr = ""
            return R()

        notices.subprocess.run = fake_run
        try:
            notices.main([os.path.join(t.dir.name, "o.txt"), "--root", "app"])
        finally:
            notices.subprocess.run = real
        self.assertTrue(all("aarch64-apple-darwin" in a for a in seen) and len(seen) == 2, seen)

    def test_third_party_md_comes_first(self):
        t = Tree()
        out = t.run()
        self.assertTrue(out.startswith("# Third-party material"), out[:80])


if __name__ == "__main__":
    unittest.main()
