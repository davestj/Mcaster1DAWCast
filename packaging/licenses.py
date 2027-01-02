#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes the licenses of all libraries inside the programs into one file:
  packaging/licenses.py FILE TARGET...
Stops if a library has a license that is not known here."""
import json
import os
import re
import subprocess
import sys

NAMES = re.compile(r"(un)?licen[sc]e|copying|copyright|notice|ofl|ufl", re.I)
NOT_TEXT = re.compile(r"\.(rs|c|h|cc|py|sh|json|toml|go|pl|ttf|spdx)$", re.I)
# All of these may be in a GPL-3.0-or-later program.
KNOWN = {
    "0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0",
    "CC0-1.0", "CDLA-Permissive-2.0", "ISC", "MIT", "MIT-0", "MPL-2.0", "OFL-1.1", "Ubuntu-font-1.0",
    "Unicode-3.0", "Unlicense", "Zlib", "GPL-2.0-only",
}
MIT = """MIT License

Copyright (c) {who}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def run(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def texts(folder):
    for path, folders, files in os.walk(folder):
        folders[:] = [f for f in folders if f not in ("tests", "examples", "benches", ".git")]
        for name in sorted(files):
            if NAMES.search(name) and not NOT_TEXT.search(name):
                with open(os.path.join(path, name), encoding="utf-8", errors="replace") as f:
                    text = "\n".join(line.rstrip() for line in f.read().splitlines()).strip()
                # Some only name the file that has the license.
                if len(text) > 150:
                    yield text


def main():
    out, targets = sys.argv[1], sys.argv[2:]
    used = set()
    for target in targets:
        tree = run("cargo", "tree", "--locked", "-p", "mcaster1dawcast", "-p", "mc1-plugins", "--target", target,
                   "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}")
        used |= {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    packages = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    ours = [p for p in packages if p["source"] and (p["name"], "v" + p["version"]) in used]
    ours.sort(key=lambda p: (p["name"], p["version"]))
    apache = next(t for p in ours for t in texts(os.path.dirname(p["manifest_path"]))
                  if t.lstrip().startswith("Apache License") and "END OF TERMS" in t)
    boost = next((t for p in packages for t in texts(os.path.dirname(p["manifest_path"]))
                  if t.startswith("Boost Software License")), None)
    found, lines = {}, []
    for p in ours:
        title = f"{p['name']} {p['version']}"
        license = p["license"] or ""
        parts = {x.strip() for x in re.split(r"\bOR\b|\bAND\b|[/()]", license) if x.strip()}
        if not parts or parts - KNOWN:
            sys.exit(f"{title}: look at its license first: {license or 'none'}")
        lines.append(f"{title}\n    {license}\n    {p['repository'] or 'https://crates.io/crates/' + p['name']}")
        who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or f"the authors of {p['name']}"
        own = list(texts(os.path.dirname(p["manifest_path"])))
        # Some packages leave the text out.
        if not own or "epaint_default_fonts" in title:
            if "MIT" in parts:
                own.append(MIT.format(who=who))
            elif "Apache-2.0" in parts:
                own.append(apache)
            elif "BSL-1.0" in parts and boost:
                own.append(boost)
            else:
                sys.exit(f"{title}: the text of {license} is missing")
        for text in own:
            found.setdefault(text, []).append(title)
    with open(out, "w", encoding="utf-8") as f:
        f.write("Mcaster1DAWCast contains these libraries. Their source code is at the addresses below and at\n"
                "https://crates.io/. The license texts follow after the list.\n\n")
        f.write("\n".join(lines) + "\n")
        for text, titles in found.items():
            f.write("\n" + "=" * 80 + "\n" + ", ".join(sorted(set(titles))) + "\n" + "-" * 80 + "\n\n" + text + "\n")
    print(f"{len(ours)} libraries, {len(found)} texts in {out}")


main()
