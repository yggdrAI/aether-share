#!/usr/bin/env python3
"""Writes THIRD-PARTY.md from what is really built in, with the licence texts the authors ship. Stops at licences that do not fit."""
import collections, json, pathlib, re, subprocess
FINE = {"MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "0BSD", "Unlicense", "CC0-1.0", "Unicode-3.0", "BSL-1.0", "MPL-2.0", "CDLA-Permissive-2.0", "Apache-2.0 WITH LLVM-exception", "WTFPL", "bzip2-1.0.6"}
def fits(x):
    x = x.replace("/", " OR ").strip()
    def split(s, w):
        out, depth, last = [], 0, 0
        for m in re.finditer(r"[()]|\b" + w + r"\b", s):
            if m[0] == "(": depth += 1
            elif m[0] == ")": depth -= 1
            elif depth == 0: out.append(s[last:m.start()]); last = m.end()
        return out + [s[last:]]
    for w, f in (("OR", any), ("AND", all)):
        p = split(x, w)
        if len(p) > 1: return f(fits(i) for i in p)
    return fits(x[1:-1]) if x.startswith("(") else x in FINE
root = pathlib.Path(__file__).resolve().parent.parent
used = set()
for target in ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"):
    t = subprocess.run(["cargo", "tree", "--workspace", "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}"], cwd=root, capture_output=True, text=True, check=True).stdout
    used |= {tuple(l.split()[:2]) for l in t.splitlines() if l.strip()}
packages = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=root, capture_output=True, text=True, check=True).stdout)["packages"]
texts, rows, bad = collections.defaultdict(list), [], []
for p in sorted(packages, key=lambda p: (p["name"], p["version"])):
    if p["source"] is None or (p["name"], "v" + p["version"]) not in used: continue
    lic = p["license"] or "see its file"
    if not p["license"] or not fits(p["license"]): bad.append(f"{p['name']} {p['version']}: {lic}")
    rows.append(f"| [{p['name']}]({p['repository'] or 'https://crates.io/crates/' + p['name']}) | {p['version']} | {lic} |")
    for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()):
        if f.is_file() and re.match(r"(?i)(licen[sc]e|copying|notice|unlicense)", f.name): texts[f.read_text(errors="replace").strip()].append(f"{p['name']} {p['version']}")
if bad: raise SystemExit("These licences need a decision:\n" + "\n".join(bad))
out = ["# Third-party software", "", f"Aether Share is built with these {len(rows)} packages. Thank you. Written by `scripts/notices.py`.", "", "| Package | Version | Licence |", "|---|---|---|", *rows, "", "# Licence texts", ""]
for t, who in sorted(texts.items(), key=lambda x: x[1]): out += ["## " + ", ".join(who), "", "```text", t.replace("```", "'''"), "```", ""]
(root / "THIRD-PARTY.md").write_text("\n".join(out)); print(len(rows), "packages,", len(texts), "different texts")
