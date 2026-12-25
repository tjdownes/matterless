#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Regenerates THIRD-PARTY-NOTICES.md and docs/licence-audit.md from `cargo metadata` (offline, --locked) and the crate sources in
# ~/.cargo/registry/src. Needs only python3 (stdlib). Run it after every change to Cargo.lock; the unit test in src/about.rs fails
# when the notices miss a crate. Fails (non-zero) on a crate without a licence field or text, or a licence it has not been taught to judge.
set -eu
cd -P "$(dirname "$0")/.."
# The crates of each shipped platform are read from their sources, so all of them must be in the registry: if cargo says a crate is
# missing, run `cargo fetch --locked` once. tools/audit.sh (CI) runs this and fails when the checked-in files differ.
META=$(mktemp -d)
trap 'rm -rf "$META"' EXIT
for t in aarch64-apple-darwin x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
  cargo metadata --format-version 1 --locked --offline --filter-platform "$t" > "$META/$t"
done
# The standard library's notices are checked-in copies (assets/rust-std), so the result does not depend on the installed toolchain.
RUST_STD=1.98
rustc --version | grep -q "^rustc $RUST_STD\." || echo "third-party-notices: assets/rust-std is from Rust $RUST_STD, this is $(rustc --version): compare them with that release's library/ sources before a release" >&2
python3 -I - "$META" "$RUST_STD" <<'PY'
import hashlib, json, os, re, sys, glob, collections

# platform -> (target, the workspace programs its installer ships: tools/bundle-macos.sh, packaging/linux, packaging/windows/build.ps1)
SHIPPED = {"macOS": ("aarch64-apple-darwin", ["matterless", "video-helper", "latex-helper", "pdf-helper"]),
           "Linux": ("x86_64-unknown-linux-gnu", ["matterless", "signin-helper", "latex-helper"]),
           "Windows": ("x86_64-pc-windows-msvc", ["matterless", "latex-helper"])}
metas = {os_: json.load(open(os.path.join(sys.argv[1], t), encoding="utf-8")) for os_, (t, _) in SHIPPED.items()}
pk = {p["id"]: p for m in metas.values() for p in m["packages"]}
members = set(metas["macOS"]["workspace_members"])

# Crates that end up in the binaries: reachable through normal (not build/dev) dependencies from the programs of a platform.
seen = collections.defaultdict(list)  # id -> platforms
for os_, m in metas.items():
    node = {n["id"]: n for n in m["resolve"]["nodes"]}
    stack = [i for i in members if pk[i]["name"] in SHIPPED[os_][1]]
    here = set()
    while stack:
        i = stack.pop()
        if i in here:
            continue
        here.add(i)
        stack += [d["pkg"] for d in node[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    for i in here:
        seen[i].append(os_)
binary = sorted((pk[i] for i in seen if i not in members), key=lambda p: (p["name"], p["version"]))
other = sorted((p for p in pk.values() if p["id"] not in seen and p["id"] not in members), key=lambda p: (p["name"], p["version"]))
metakeys = {(p["name"], p["version"]) for p in pk.values()}

# Cargo.lock crates with a source (= not ours) that cargo could not resolve for a shipped platform: other platforms only.
lock = open("Cargo.lock", encoding="utf-8").read().split("[[package]]")[1:]
lockcrates = set()
for blk in lock:
    if re.search(r'^source = ', blk, re.M):
        lockcrates.add((re.search(r'^name = "(.*)"', blk, re.M).group(1), re.search(r'^version = "(.*)"', blk, re.M).group(1)))
elsewhere = sorted(lockcrates - metakeys)

# ---- licence judgement -------------------------------------------------------------------------------------------------
OK = {  # atom -> why it is fine under GPL-3.0-or-later
    "MIT": "permissive", "Apache-2.0": "compatible with GPL-3.0 (not with GPL-2.0-only)", "Apache-2.0 WITH LLVM-exception": "Apache-2.0 with an added permission", "ISC": "permissive", "BSD-2-Clause": "permissive",
    "BSD-3-Clause": "permissive", "0BSD": "permissive", "Zlib": "permissive", "Unicode-3.0": "permissive (data and code)",
    "Unlicense": "public-domain dedication", "MIT-0": "permissive", "CC0-1.0": "public-domain dedication", "BSL-1.0": "permissive",
    "WTFPL": "FSF lists it as GPL-compatible",
    "MPL-2.0": "MPL-2.0 section 3.3 allows combination with GPL-3.0; the MPL-covered files stay under MPL (source: the crate on crates.io)",
    "CDLA-Permissive-2.0": "permissive data licence (Mozilla CA list); notice must be kept",
    "GPL-3.0-or-later": "our own licence",
}
UNCLEAR = {  # fonts: free licences the FSF calls GPL-incompatible as a combined *licence*; here they are separate data files (aggregation)
    "OFL-1.1": "SIL OFL 1.1 font: the FSF calls it GPL-incompatible; the font files are separate data embedded as bytes, not linked code (mere aggregation), but this is a judgement for the owner",
    "Ubuntu-font-1.0": "Ubuntu Font Licence 1.0: free, but the FSF lists it as GPL-incompatible; separate font data embedded as bytes (aggregation), a judgement for the owner",
}
BAD = {"GPL-2.0-only": "GPL-2.0-only cannot be combined into a GPL-3.0 work", "SSPL-1.0": "not free", "EUPL-1.1": "incompatible", "CDDL-1.0": "incompatible",
       "CDDL-1.1": "incompatible", "OpenSSL": "advertising clause", "SSLeay": "advertising clause", "CC-BY-NC-4.0": "non-commercial", "LicenseRef-proprietary": "proprietary"}
PREF = ["MIT", "Apache-2.0", "ISC", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "Zlib", "Unlicense", "CC0-1.0"]
RANK = {"ok": 0, "unclear": 1, "bad": 2}

def tokens(s):
    return re.findall(r"\(|\)|[A-Za-z0-9.+\-]+", s)

def parse(s):
    t = tokens(s)
    pos = 0
    def peek():
        return t[pos] if pos < len(t) else None
    def atom():
        nonlocal pos
        x = peek()
        pos += 1
        if x == "(":
            e = orx()
            pos += 1
            return e
        if x in (None, "AND", "OR", "WITH", ")"):
            raise SystemExit("cannot parse licence expression: " + s)
        if t[pos:pos + 2] == ["WITH", "LLVM-exception"]:
            pos += 2
            x += " WITH LLVM-exception"
        return ("atom", x)
    def andx():
        nonlocal pos
        xs = [atom()]
        while peek() == "AND":
            pos += 1
            xs.append(atom())
        return xs[0] if len(xs) == 1 else ("and", xs)
    def orx():
        nonlocal pos
        xs = [andx()]
        while peek() == "OR":
            pos += 1
            xs.append(andx())
        return xs[0] if len(xs) == 1 else ("or", xs)
    e = orx()
    if pos != len(t):
        raise SystemExit("cannot parse licence expression (only WITH LLVM-exception is handled): " + s)
    return e

def judge(e):
    """-> (status, relied-on text, notes list)"""
    if e[0] == "atom":
        a = e[1]
        if a in OK: return "ok", a, []
        if a in UNCLEAR: return "unclear", a, [UNCLEAR[a]]
        if a in BAD: return "bad", a, [BAD[a]]
        raise SystemExit("unknown licence %r: teach tools/third-party-notices.sh whether it is GPL-3.0-or-later compatible" % a)
    rs = [judge(x) for x in e[1]]
    if e[0] == "and":
        return max((r[0] for r in rs), key=RANK.get), " AND ".join(dict.fromkeys(r[1] for r in rs)), [n for r in rs for n in r[2]]
    best = min(rs, key=lambda r: (RANK[r[0]], min([PREF.index(w) for w in re.findall(r"[A-Za-z0-9.+\-]+", r[1]) if w in PREF] or [99])))
    return best

def norm(expr):
    return re.sub(r"\s*/\s*", " OR ", expr.strip())

for p in binary + other:
    if not p["license"]:
        raise SystemExit("crate %s %s has no licence field (license_file=%s): decide by hand" % (p["name"], p["version"], p.get("license_file")))
    p["j"] = judge(parse(norm(p["license"])))

# ---- licence texts -----------------------------------------------------------------------------------------------------
LIC = re.compile(r"^(LICEN[CS]E|COPYING|UNLICENSE|NOTICE|COPYRIGHT)", re.I)
def key(t):
    return hashlib.sha256(" ".join(t.split()).encode()).hexdigest()

texts = collections.OrderedDict()   # key -> [text, [crates]]
missing = []
def add_text(label, text):
    k = key(text)
    texts.setdefault(k, [text.strip("\n"), []])[1].append(label)

for p in binary:
    d = os.path.dirname(p["manifest_path"])
    files = []  # also the licences of vendored code and data in subdirectories (aws-lc, ring's fiat, chrono-tz's tz, ...)
    for root, dirs, names in os.walk(d):
        dirs[:] = sorted(x for x in dirs if x != "tests")
        under = os.path.relpath(root, d)
        for f in sorted(names):
            if not f.endswith(".rs") and (LIC.match(f) or LIC.match(os.path.basename(under))):  # the second: a LICENSES/ directory
                files.append(os.path.normpath(os.path.join(under, f)).replace(os.sep, "/"))
    lf = p.get("license_file")
    if lf and os.path.normpath(lf) not in files and os.path.isfile(os.path.join(d, lf)):
        files.append(lf)
    if not any(("/" not in f or f.startswith(("LICENSE", "LICENCE"))) and os.path.basename(f).upper().startswith(("LICEN", "COPYING", "UNLICENSE")) for f in files):  # none of its own, only perhaps vendored ones
        missing.append(p)
    for f in files:
        add_text("%s %s" % (p["name"], p["version"]) + (" (%s)" % f if "/" in f else ""), open(os.path.join(d, f), encoding="utf-8", errors="replace").read())

# Files whose own header names another licence than the crate declares and that are compiled into the Linux app (found by searching the
# sources of all crates for LGPL and GPL headers, 2026-12-25; repeat it when a wayland crate changes version).
LGPL = [  # crate, file, what becomes of it
    ("wayland-protocols-plasma", "plasma-wayland-protocols/src/protocols/blur.xml", "`wayland-scanner` generates Rust code from it (interface tables and request wrappers), and winit calls that code"),
    ("wayland-protocols-misc", "protocols/server-decoration.xml", "code is generated from it and compiled, but no crate here calls it, so the linker should drop it"),
]
for i, (crate, f, use) in enumerate(LGPL):
    p = next(p for p in binary if p["name"] == crate)
    head = open(os.path.join(os.path.dirname(p["manifest_path"]), f), encoding="utf-8").read().split("</copyright>")[0]
    if "SPDX-License-Identifier: LGPL-2.1-or-later" not in head:
        raise SystemExit("%s: %s is no longer LGPL-2.1-or-later: review LGPL in this script" % (crate, f))
    LGPL[i] = (crate, p["version"], f, use, ", ".join(re.findall(r"SPDX-FileCopyrightText: (.*)", head)))

# The Rust standard library is linked into every program but is not in Cargo.lock.
STD = [  # part, licence as declared, file in assets/rust-std
    ("the library itself", "MIT OR Apache-2.0", "rust-LICENSE-MIT.txt"),
    ("backtrace (in std)", "MIT OR Apache-2.0", "backtrace.txt"),
    ("std::sync::mpmc from crossbeam-channel (in std)", "MIT OR Apache-2.0", "std-mpmc.txt"),
    ("stdarch (in core)", "MIT OR Apache-2.0", "stdarch.txt"),
    ("portable-simd (in core)", "MIT OR Apache-2.0", "portable-simd.txt"),
    ("Unicode tables (in core)", "Unicode-3.0", "unicode-tables.txt"),
    ("compiler-builtins", "MIT AND Apache-2.0 WITH LLVM-exception", "compiler-builtins.txt"),
    ("libm (in compiler-builtins)", "MIT", "libm.txt"),
    ("addr2line 0.25.1", "Apache-2.0 OR MIT", "addr2line-0.25.1.txt"),
    ("adler2 2.0.1", "0BSD OR MIT OR Apache-2.0", "adler2-2.0.1.txt"),
    ("cfg-if 1.0.4", "MIT OR Apache-2.0", "cfg-if-1.0.4.txt"),
    ("gimli 0.32.3", "MIT OR Apache-2.0", "gimli-0.32.3.txt"),
    ("hashbrown 0.17.1", "MIT OR Apache-2.0", "hashbrown-0.17.1.txt"),
    ("libc 0.2.185", "MIT OR Apache-2.0", "libc-0.2.185.txt"),
    ("memchr 2.7.6", "Unlicense OR MIT", "memchr-2.7.6.txt"),
    ("miniz_oxide 0.8.9", "MIT OR Zlib OR Apache-2.0", "miniz_oxide-0.8.9.txt"),
    ("object 0.37.3", "Apache-2.0 OR MIT", "object-0.37.3.txt"),
    ("rustc-demangle 0.1.27", "MIT OR Apache-2.0", "rustc-demangle-0.1.27.txt"),
]
for part, _, f in STD:
    add_text("Rust standard library: " + part, open("assets/rust-std/" + f, encoding="utf-8").read())

# Crates whose published source has no licence file (workspace crates keep it at the repository root): add the standard text of the
# licence we rely on, and name the copyright holders from the crate's own metadata (printed in a table below).
fonts = glob.glob(os.path.expanduser("~/.cargo/registry/src/*/epaint_default_fonts-*/fonts"))
fonts = [f for f in fonts if os.path.exists(f + "/OFL.txt")]
if len(fonts) != 1:
    raise SystemExit("epaint_default_fonts sources not found (or ambiguous): " + repr(fonts))
fd = fonts[0]
rd = lambda p: open(p, encoding="utf-8").read()

MIT_BODY = """MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR
ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""
def std_text(atom):
    if atom == "MIT":
        return MIT_BODY
    if atom == "OFL-1.1":
        return rd(fd + "/OFL.txt").strip("\n")
    if atom == "Ubuntu-font-1.0":
        return rd(fd + "/UFL.txt").strip("\n")
    cands = {"Apache-2.0": ("Apache License", "APPENDIX"), "BSL-1.0": ("Boost Software License", ""), "WTFPL": ("DO WHAT THE FUCK", "")}.get(atom)
    if cands:
        hit = [t for t, _ in texts.values() if cands[0] in t and cands[1] in t]
        if hit:
            return min(hit, key=len)
    return None
nofile = []
for p in list(missing):
    atoms = [a for a in re.findall(r"[A-Za-z0-9.+\-]+", p["j"][1]) if a != "AND"]
    got = [(a, std_text(a)) for a in atoms]
    if not all(t for _, t in got):  # a sibling crate of the same repository and licence carries the text
        same = ["%s %s" % (q["name"], q["version"]) for q in binary if q is not p and q.get("repository") and (q["repository"], q["license"]) == (p.get("repository"), p["license"])]
        got = [(None, next((t for t, labels in texts.values() if set(labels) & set(same)), None))]
    if all(t for _, t in got):
        for a, t in got:
            add_text("%s %s" % (p["name"], p["version"]), t)
        nofile.append(p)
        missing.remove(p)

# ---- bundled assets ----------------------------------------------------------------------------------------------------
katex = next(p for p in binary if p["name"] == "ratex-katex-fonts")  # its MIT covers the code, not the fonts (its FONT_NOTICE.txt)
ASSETS = [  # name, what, licence, text file
    ("Inter (InterVariable.ttf)", "text font, assets/", "OFL-1.1", "assets/Inter-LICENSE.txt"),
    ("emoji-data (emoji-names.tsv, from iamcal/emoji-data)", "emoji names, assets/", "MIT", "assets/emoji-data-LICENSE.txt"),
    ("Hack-Regular (egui default monospace font)", "via epaint_default_fonts; the font's own notice says: Hack is MIT, DejaVu parts are public domain, Bitstream Vera parts are under the Bitstream Vera licence", "MIT AND Bitstream-Vera", fd + "/Hack-Regular.txt"),
    ("Ubuntu-Light (egui default proportional font)", "via epaint_default_fonts", "Ubuntu-font-1.0", fd + "/UFL.txt"),
    ("NotoEmoji-Regular (egui monochrome emoji fallback)", "via epaint_default_fonts", "OFL-1.1", fd + "/OFL.txt"),
    ("emoji-icon-font and the egui-icons subset", "via epaint_default_fonts", "MIT", fd + "/emoji-icon-font-mit-license.txt"),
    ("KaTeX fonts (KaTeX_*.ttf, formulas)", "in `matterless-latex`, via ratex-katex-fonts, from KaTeX", "OFL-1.1", os.path.dirname(katex["manifest_path"]) + "/fonts/OFL.txt"),
]
hayro = {os.path.basename(d).rsplit("-", 1)[0]: d for d in (os.path.dirname(p["manifest_path"]) for p in binary) if "/hayro-" in d}
ASSETS += [  # what the PDF helper falls back on when a file does not carry its own
    ("Foxit fonts (14 PDF standard fonts)", "via hayro-font, in matterless-pdf", "BSD-3-Clause", hayro["hayro-font"] + "/assets/LICENSE_FOXIT"),
    ("Adobe character maps (cmap-resources)", "via hayro-cmap, in matterless-pdf", "BSD-3-Clause", hayro["hayro-cmap"] + "/assets/LICENSE.txt"),
    ("CMYK and Lab colour profiles", "via hayro-interpret, in matterless-pdf", "CC0-1.0", hayro["hayro-interpret"] + "/assets/CGATS_LICENSE.txt"),
]
LOGO = ("matterless logo and app icon (assets/logo/)", "original work of the project", "GPL-3.0-or-later", None)

def fence(t):
    n = max([len(m) for m in re.findall(r"`+", t)] + [2]) + 1
    return "`" * n

out = []
w = out.append
w("# Third-party notices\n")
w("<!-- Generated by tools/third-party-notices.sh from Cargo.lock and the crate sources. Do not edit by hand. -->\n")
w("matterless is free software under the GNU General Public License, version 3 or (at your option) any later version (file `LICENSE`). "
  "It is built from the Rust crates and bundles the files listed below, each under its own licence. This file reproduces their notices. "
  "Whether each licence is compatible with the GPL is judged in `docs/licence-audit.md`.\n")
w("The macOS app also bundles FFmpeg and its libraries (copied from Homebrew) for the separate `video-helper` program; their notices are in "
  "`THIRD-PARTY-FFMPEG.md` (generated by `tools/ffmpeg-notices.sh`) and the written source offer is `SOURCE-OFFER.md`.\n")
w("## Bundled assets\n")
w("| Asset | Licence | Note |\n|---|---|---|")
for n, why, lic, _ in ASSETS + [LOGO]:
    w("| %s | %s | %s |" % (n, lic, why))
w("")
asset_texts = collections.OrderedDict()
for n, why, lic, f in ASSETS:
    t = rd(f)
    asset_texts.setdefault(key(t), [t.strip("\n"), []])[1].append(n)
for t, names in asset_texts.values():
    w("### Licence text for: " + "; ".join(names) + "\n")
    f = fence(t)
    w(f + "text\n" + t + "\n" + f + "\n")
w("The logo files are GPL-3.0-or-later like the program (see `assets/logo/README.md`).\n")

w("## Rust crates in the binaries (%d)\n" % len(binary))
w("Everything reachable through normal dependencies of the programs each installer ships: macOS (Apple silicon: `matterless`, `video-helper`, `matterless-latex`, `matterless-pdf`), Linux (x86_64: `matterless`, `matterless-signin`, `matterless-latex`) and Windows (x86_64: `matterless`, `matterless-latex`). The last column says which; this one file is in every installer. WebKitGTK and GTK themselves are the system's libraries and are not bundled. Build-only and test-only crates are listed in the next section.\n")
w("| Crate | Version | Licence (as declared) | In |\n|---|---|---|---|")
for p in binary:
    w("| %s | %s | %s | %s |" % (p["name"], p["version"], p["license"], ", ".join(seen[p["id"]])))
w("")
w("## Rust standard library (Rust %s)\n" % sys.argv[2])
w("Linked into every program of every platform, with the crates it is built from. Where a choice is offered we rely on MIT; the texts are in the next section.\n")
w("| Part | Licence (as declared) |\n|---|---|")
for part, lic, _ in STD:
    w("| %s | %s |" % (part, lic))
w("")
w("## Parts under the GNU LGPL, version 2.1 or later (Linux)\n")
w("The Linux app contains code generated from these Wayland protocol descriptions, although their crates declare MIT. You may use, change and share them under the LGPL (its text is in the next section); "
  "in matterless they are distributed under the GPL, version 3 or later, as section 3 of the LGPL allows.\n")
w("| File | Copyright | Source code |\n|---|---|---|")
for crate, v, f, _, who in LGPL:
    w("| `%s` | %s | https://crates.io/crates/%s/%s |" % (f, who, crate, v))
w("")
w("## Licence texts of the crates\n")
w("Each text is printed once, followed by the crates whose source tree carries exactly that text (whitespace aside; a path in brackets is code or data the crate carries under its own licence). A crate declared `MIT OR Apache-2.0` is offered under both; we rely on the option named in the audit.\n")
n = 0
for t, labels in texts.values():
    n += 1
    w("### Text %d\n" % n)
    w("Used by: " + ", ".join(sorted(set(labels))) + "\n")
    f = fence(t)
    w(f + "text\n" + t + "\n" + f + "\n")
if nofile:
    w("### Copyright holders of crates whose source carries no licence file\n")
    w("For these the standard text of the licence we rely on is printed above; the copyright holders are those the crate names in its own metadata.\n")
    w("| Crate | Version | Licence | Authors (from the crate) | Repository |\n|---|---|---|---|---|")
    for p in nofile:
        w("| %s | %s | %s | %s | %s |" % (p["name"], p["version"], p["license"], "; ".join(p["authors"]) or "(none named)", p.get("repository") or "(none)"))
    w("")
if missing:
    raise SystemExit("no licence text for: " + ", ".join(p["name"] for p in missing))

w("## Crates that are not in the binaries\n")
w("Build-time and test-only crates (they are not distributed), and crates that only platforms without an installer use. Listed so that every crate in `Cargo.lock` is named here.\n")
w("| Crate | Version | Licence (as declared) |\n|---|---|---|")
for p in other:
    w("| %s | %s | %s |" % (p["name"], p["version"], p["license"]))
for nme, v in elsewhere:
    w("| %s | %s | not checked: used only on other platforms, source not available offline |" % (nme, v))
w("")
open("THIRD-PARTY-NOTICES.md", "w", encoding="utf-8").write("\n".join(out))

# ---- audit -------------------------------------------------------------------------------------------------------------
a = []
w = a.append
w("# Licence audit\n")
w("<!-- Generated by tools/third-party-notices.sh. Do not edit by hand. -->\n")
w("Question: may the combined work (matterless plus everything in `THIRD-PARTY-NOTICES.md`) be distributed under GPL-3.0-or-later? "
  "Scope: Rust crates in the macOS, Linux and Windows binaries (%d), build/test-only crates (%d), crates only other platforms use (%d, not inspected), bundled assets. "
  "This is an engineering review, not legal advice.\n" % (len(binary), len(other), len(elsewhere)))
by = collections.defaultdict(list)
for p in binary:
    by[p["license"]].append(p)
byo = collections.defaultdict(list)
for p in other:
    byo[p["license"]].append(p)
def names(ps):
    ns = sorted(set(p["name"] for p in ps))
    return ", ".join(ns) if len(ns) <= 8 else "%d crates (%s, ...)" % (len(ns), ", ".join(ns[:4]))
def row(expr, ps):
    st, rely, notes = ps[0]["j"]
    verdict = {"ok": "yes", "unclear": "UNCLEAR", "bad": "NO"}[st]
    why = "relied on **%s**" % rely
    if notes:
        why += "; " + "; ".join(sorted(set(notes)))
    return "| `%s` | %s | %s | %s |" % (expr, names(ps), verdict, why.replace("|", "/"))
w("## Rust crates in the binaries\n")
w("| Licence expression | Crates | Compatible | Why / option relied on |\n|---|---|---|---|")
for e in sorted(by):
    w(row(e, by[e]))
w("")
w("## Rust standard library (Rust %s, in every program)\n" % sys.argv[2])
w("| Licence expression | Parts | Compatible | Why / option relied on |\n|---|---|---|---|")
bystd = collections.defaultdict(list)
for part, lic, _ in STD:
    bystd[lic].append({"name": part, "j": judge(parse(lic))})
for e in sorted(bystd):
    w(row(e, bystd[e]))
w("")
w("## Build-only and test-only crates (not distributed)\n")
w("| Licence expression | Crates | Compatible | Why / option relied on |\n|---|---|---|---|")
for e in sorted(byo):
    w(row(e, byo[e]))
w("")
w("## Bundled assets\n")
w("| Asset | Licence | Compatible | Why |\n|---|---|---|---|")
for n_, why, lic, _ in ASSETS + [LOGO]:
    st = judge(parse(re.sub("Bitstream-Vera", "MIT", lic)))[0]
    if "OFL" in lic or "Ubuntu" in lic: st = "unclear"
    v = {"ok": "yes", "unclear": "UNCLEAR"}[st]
    w("| %s | %s | %s | %s |" % (n_, lic, v, (UNCLEAR.get(lic, "") if st == "unclear" else "permissive / our own") if "Hack" not in n_ else "Hack: MIT; DejaVu parts public domain; Bitstream Vera licence is permissive (the font may not be sold by itself)"))
w("")
unclear = [(e, ps) for e, ps in by.items() if ps[0]["j"][0] != "ok"]
bad = [e for e, ps in list(by.items()) + list(byo.items()) if ps[0]["j"][0] == "bad"]
w("## Findings\n")
w("- **Incompatible:** " + (", ".join(bad) if bad else "none.") + "\n")
w("- **Decision (2026-12-21):** the owner keeps Inter, Noto Emoji and Ubuntu-Light. Open risk: a recipient applying the FSF's view that OFL-1.1 and the Ubuntu Font Licence are GPL-incompatible as licences for programs; they are embedded as data (aggregation); revisit before any binary distribution to others.\n")
w("- **Unclear (decided, see above):** the OFL-1.1 and Ubuntu-font-1.0 fonts above (Inter, Noto Emoji, Ubuntu-Light, and the `epaint_default_fonts` crate that carries them). "
  "The FSF lists both licences as GPL-incompatible as licences for *programs*; fonts embedded as data bytes and drawn through a font engine are generally treated as separate works "
  "(mere aggregation), and both licences allow bundling with software. The risk is a stricter reading by a recipient. Mitigation if wanted: replace the egui default fonts with system fonts or MIT/public-domain fonts and keep Inter only.\n")
w("- **KaTeX fonts (added 2026-12-24, OFL-1.1):** the same position as Inter and Noto Emoji: font files embedded as data. The owner's decision above predates them; confirm it covers them before a release.\n")
w("- **`self_cell`** is `Apache-2.0 OR GPL-2.0-only`: we rely on Apache-2.0, so the GPL-2.0-only option does not apply.\n")
w("- **`ffmpeg-next` / `ffmpeg-sys-next`** are WTFPL wrappers (fine). FFmpeg itself is linked dynamically by `video-helper`. **Decision (2026-12-20, owner TJ Downes): ship the GPL build with notices and a source offer.** "
  "`tools/bundle-macos.sh` copies the Homebrew FFmpeg libraries and the libraries they link (12 formulae, 19 libraries) into `matterless.app/Contents/Frameworks`. Homebrew's ffmpeg 9.1 is `GPL-3.0-or-later` (`ffmpeg -L` agrees: configured `--enable-gpl --enable-version3`, with x264 and x265, `GPL-2.0-or-later`); "
  "xz `0BSD AND GPL-2.0-or-later`, lame `LGPL-2.0-or-later`, mpg123 `LGPL-2.1-only`, openssl `Apache-2.0`, libvpx, opus, svt-av1 `BSD-3-Clause`, dav1d `BSD-2-Clause`, libvmaf `BSD-2-Clause-Patent`. "
  "All are compatible with this GPL-3.0-or-later work (GPL-2.0-only would not be; none is). Obligations met: the notices and licence texts are generated into `THIRD-PARTY-FFMPEG.md` by `tools/ffmpeg-notices.sh` (inside the app and the dmg's `Licenses` folder); the written source offer (GPL-3.0 section 6, three years, upstream URLs and sha256, FFmpeg configuration, how to rebuild or replace the libraries given library validation) is `SOURCE-OFFER.md`; the release workflow attaches the corresponding source archives to the release page. "
  "Checked by `tools/sign-macos.sh` (the dmg must carry the files). **Still open (bead mtl-ff4v.12, later):** a decoder-only LGPL FFmpeg linked statically into the helper would remove the GPL weight, the H.264/HEVC encoders and libvmaf that the helper never uses (patents, 38 MB) and the rebuild caveat. This is an engineering review, not legal advice; the owner decides whether it is adequate.\n")
w("- **`aws-lc-sys` / `ring`**: their licence files mention OpenSSL/SSLeay, but the OpenSSL-derived parts are Apache-2.0 (no advertising clause).\n")
w("- **`webpki-roots`** (CDLA-Permissive-2.0, Mozilla CA list) is compiled in through tungstenite's feature but not used for verification; the notice is kept anyway.\n")
w("- **LGPL-2.1-or-later protocol files on Linux (bead mtl-zn3a, 2026-12-25).** Two crates declare MIT but carry Wayland protocol descriptions under the LGPL, and Rust code is generated from them at build time: "
  + "; ".join("`%s` %s, `%s` (%s): %s" % (c, v, f, who, use) for c, v, f, use, who in LGPL) + ". "
  "The other LGPL files of `wayland-protocols-plasma` are compiled the same way, but winit uses only `blur`. Read from the crates' sources; no Linux binary was inspected. We treat the generated code as derived from the files, the careful reading. "
  "**Compatible:** section 3 of the LGPL lets us apply the GPL, version 3 or later. What is then due is what the GPL asks of the whole app: the notices and licence text (`THIRD-PARTY-NOTICES.md`, in every Linux package) and the complete source "
  "(this repository, and the exact crate versions of `Cargo.lock` on crates.io, which must stay available as long as we offer the binaries). "
  "A version of the app under another, commercial licence could not use section 3; that is a question for the owner (options in the bead).\n")
w("- **Not inspected:** %d crates in `Cargo.lock` that only platforms without an installer (Android, web, BSD) build. They are not in any shipped binary. "
  "Before shipping for another platform, add it to SHIPPED in this script.\n" % len(elsewhere))
w("- %d crates publish no licence file; `THIRD-PARTY-NOTICES.md` prints the standard text of the licence relied on and the authors named in the crate metadata. Where a crate declares `MIT OR Apache-2.0` this is the text of MIT.\n" % len(nofile))
open("docs/licence-audit.md", "w", encoding="utf-8").write("\n".join(a))
print("binary crates %d, other %d, other-platform %d, distinct texts %d" % (len(binary), len(other), len(elsewhere), len(texts)))
PY
