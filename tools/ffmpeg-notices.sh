#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# The notices and the written source offer for the native libraries the macOS app bundles (spec 072, docs/licence-audit.md).
#   tools/ffmpeg-notices.sh [OUTDIR]            write THIRD-PARTY-FFMPEG.md and SOURCE-OFFER.md (default: the repository root)
#   tools/ffmpeg-notices.sh --fetch-sources DIR download the corresponding source of every bundled library into DIR, checked against
#                                               the sha256 Homebrew records (CI attaches it to the release; needs network)
# It finds the libraries the way tools/bundle-macos.sh copies them: every /opt/homebrew library that target/release/video-helper
# links, recursively (so build it first). Each one is traced to its Homebrew formula; name, version, licence and source URL come from
# `brew info --json=v1`, the licence texts from the formula's Cellar folder. Needs python3 (stdlib), brew, otool. Output is
# deterministic for one set of Homebrew versions. bundle-macos.sh writes the files into the app and warns when the checked-in copies differ.
set -eu
cd -P "$(dirname "$0")/.."
[ -f target/release/video-helper ] || { echo "build first: target/release/video-helper is missing (cargo build --release --workspace)" >&2; exit 1; }
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
exec python3 -I - "$VERSION" "$@" <<'PY'
import collections, glob, hashlib, json, os, re, subprocess, sys, urllib.request

version, args = sys.argv[1], sys.argv[2:]
CELLAR = os.path.realpath("/opt/homebrew/Cellar")
OWNER = "https://github.com/tjdownes/matterless"

def run(*cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout

# ---- the library closure (same rule as bundle_libs in tools/bundle-macos.sh) ----------------------------------------------
libs, todo = {}, ["target/release/video-helper"]  # dylib name -> real path
while todo:
    for line in run("otool", "-L", todo.pop()).splitlines()[1:]:
        dep = line.split()[0]
        if dep.startswith("/opt/homebrew/") and os.path.basename(dep) not in libs:
            libs[os.path.basename(dep)] = os.path.realpath(dep)
            todo.append(dep)
if not libs:
    raise SystemExit("video-helper links no /opt/homebrew library: nothing to report (is this the macOS build?)")

pkgs = collections.OrderedDict()  # formula -> {version, dir, dylibs}
for name, real in sorted(libs.items()):
    m = re.match(re.escape(CELLAR) + r"/([^/]+)/([^/]+)/", real)
    if not m:
        raise SystemExit("%s resolves to %s, outside the Homebrew Cellar: cannot name its formula" % (name, real))
    p = pkgs.setdefault(m.group(1), {"version": m.group(2), "dir": "%s/%s/%s" % (CELLAR, m.group(1), m.group(2)), "dylibs": []})
    p["dylibs"].append(name)
pkgs = collections.OrderedDict(sorted(pkgs.items()))

info = {d["name"]: d for d in json.loads(run("brew", "info", "--json=v1", *pkgs))}
for f, p in pkgs.items():
    d = info[f]
    st = d["versions"]["stable"]
    if p["version"] != st + ("_%d" % d["revision"] if d["revision"] else ""):  # installed 9.1_1 is stable 9.1 revision 1
        raise SystemExit("%s: installed %s but Homebrew's current formula is %s, so the source URL below would be for another version: brew upgrade first" % (f, p["version"], st))
    if not d["license"]:
        raise SystemExit("formula %s has no licence field: decide by hand" % f)
    p.update(license=d["license"], home=d["homepage"], url=d["urls"]["stable"], formula=d["ruby_source_path"], fsha=d["ruby_source_checksum"]["sha256"], tap=d.get("tap_git_head") or "")

# ---- FFmpeg: licence and configuration, read from the build that made the libraries ----------------------------------------
ffbin = pkgs["ffmpeg"]["dir"] + "/bin/ffmpeg"
banner = subprocess.run([ffbin, "-L"], check=True, capture_output=True, text=True)  # ffmpeg prints its banner on stderr
banner = banner.stdout + banner.stderr
conf = re.search(r"^\s*configuration:\s*(.*)$", banner, re.M).group(1)
flags = conf.split()
if "--enable-nonfree" in flags:
    raise SystemExit("this FFmpeg is built --enable-nonfree: it cannot be redistributed")
gpl, v3 = "--enable-gpl" in flags, "--enable-version3" in flags
ff_lic = {(True, True): "GPL-3.0-or-later", (True, False): "GPL-2.0-or-later", (False, True): "LGPL-3.0-or-later", (False, False): "LGPL-2.1-or-later"}[(gpl, v3)]
said = re.search(r"(GNU (?:Lesser )?General Public License).*?either version (\d)", banner, re.S)
want = ("GNU General Public License" if gpl else "GNU Lesser General Public License", "3" if v3 else "2")
if not said or said.groups() != want:  # `ffmpeg -L` and the configure flags must agree, or the statement below would be wrong
    raise SystemExit("`ffmpeg -L` (%s) and the configuration flags (%s) disagree about the licence: check by hand" % (said and said.groups(), want))
ffver = pkgs["ffmpeg"]["version"].split("_")[0]

# ---- licence texts -----------------------------------------------------------------------------------------------------------
LIC = re.compile(r"^(COPYING|LICEN[CS]E|UNLICENSE)", re.I)
def key(t):
    return hashlib.sha256(" ".join(t.split()).encode()).hexdigest()
texts = collections.OrderedDict()
nofile = []
for f, p in pkgs.items():
    files = sorted(x for x in os.listdir(p["dir"]) if LIC.match(x) and os.path.isfile(p["dir"] + "/" + x))
    if not files:
        nofile.append(f)
    for x in files:
        t = open(p["dir"] + "/" + x, encoding="utf-8", errors="replace").read().strip("\n")
        texts.setdefault(key(t), [t, []])[1].append("%s (%s)" % (f, x))

def fence(t):
    return "`" * (max([len(m) for m in re.findall(r"`+", t)] + [2]) + 1)

# ---- sources (what --fetch-sources downloads, and what the offer lists) -----------------------------------------------------
def source(p):
    u = p["url"]
    if u["checksum"]:
        return u["url"], "sha256 " + u["checksum"], os.path.basename(u["url"])
    return u["url"], "git revision " + u["revision"], None

if args[:1] == ["--fetch-sources"]:
    if len(args) != 2:
        raise SystemExit("usage: tools/ffmpeg-notices.sh --fetch-sources DIR")
    out = os.path.abspath(args[1])  # git -C <repo> resolves a relative -o against the repo
    os.makedirs(os.path.join(out, "formulae"), exist_ok=True)

    def download(url, want):  # 60 s per request, 3 tries, sha256 checked
        for attempt in (1, 2, 3):
            try:
                with urllib.request.urlopen(url, timeout=60) as r:
                    data = r.read()
                break
            except OSError as e:
                if attempt == 3:
                    raise SystemExit("%s: %s" % (url, e))
        got = hashlib.sha256(data).hexdigest()
        if got != want:
            raise SystemExit("%s: sha256 %s does not match Homebrew's %s" % (url, got, want))
        return data

    for f, p in pkgs.items():
        url, _, fname = source(p)
        if fname:
            dest = os.path.join(out, "%s-%s" % (f, fname) if f not in fname else fname)
            open(dest, "wb").write(download(url, p["url"]["checksum"]))
        else:  # a git revision (x264): clone, check out, archive
            rev, repo = p["url"]["revision"], os.path.join(out, f + ".git")
            run("git", "clone", "--quiet", url, repo)
            run("git", "-C", repo, "checkout", "--quiet", rev)
            run("git", "-C", repo, "archive", "--format=tar.gz", "-o", os.path.join(out, "%s-%s-%s.tar.gz" % (f, p["version"], rev[:12])), rev)
            run("rm", "-rf", repo)
        # the formula is part of the source (patches, build flags): libvpx's has an inline `patch :DATA`
        # at the commit brew's checksum is for: homebrew-core HEAD may already have a newer version
        if not re.fullmatch(r"[0-9a-f]{40}", p["tap"]):
            raise SystemExit("%s: brew gave no homebrew-core commit (tap_git_head): cannot fetch the formula it checked" % f)
        open(os.path.join(out, "formulae", f + ".rb"), "wb").write(download("https://raw.githubusercontent.com/Homebrew/homebrew-core/%s/%s" % (p["tap"], p["formula"]), p["fsha"]))
        print("fetched", f, p["version"])
    sys.exit(0)

# ---- THIRD-PARTY-FFMPEG.md ---------------------------------------------------------------------------------------------------
out_dir = args[0] if args else "."
o = []
w = o.append
w("# Third-party notices: bundled native libraries (macOS app)\n")
w("<!-- Generated by tools/ffmpeg-notices.sh from the Homebrew packages the app was built with. Do not edit by hand. -->\n")
w("The macOS app (`matterless.app`, in the dmg) contains, in `Contents/Frameworks`, the FFmpeg shared libraries and the libraries they need, copied from Homebrew "
  "(`tools/bundle-macos.sh`). Only the separate `video-helper` program loads them (poster frames and playback). The versions below are those this file was generated for; "
  "the copy in the dmg is generated from the exact libraries that dmg contains. The Rust crates and bundled fonts are in `THIRD-PARTY-NOTICES.md`.\n")
w("## Bundled native libraries (macOS app)\n")
w("| Package (Homebrew formula) | Version | Licence (SPDX, as Homebrew declares it) | Upstream | Libraries in the app |\n|---|---|---|---|---|")
for f, p in pkgs.items():
    w("| %s | %s | %s | %s | %s |" % (f, p["version"], p["license"], p["home"], ", ".join(p["dylibs"])))
w("")
w("**FFmpeg here is a %s build.** Homebrew's `ffmpeg` %s was configured with `%s`, and `ffmpeg -L` says it is under the %s, version %s or (at your option) any later version%s. "
  "matterless is GPL-3.0-or-later, so the app and these libraries can be distributed together under GPL-3.0-or-later. Every other bundled library is under a licence compatible with that (see `docs/licence-audit.md` in the source). "
  "This is an engineering review, not legal advice.\n"
  % (ff_lic, ffver, " ".join(f for f in flags if f in ("--enable-gpl", "--enable-version3")), want[0], want[1], "; it links x264 and x265 (GPL-2.0-or-later)" if "--enable-libx264" in flags and "--enable-libx265" in flags else ""))
w("The corresponding source of every library above, and how to rebuild or replace them, is in `SOURCE-OFFER.md` (next to this file).\n")
w("### FFmpeg build configuration (`ffmpeg -buildconf`)\n")
w("```text\n%s\n```\n" % conf)
w("## Licence texts\n")
w("Each text is copied from the Homebrew package folder (`COPYING*`, `LICENSE*`) and printed once, followed by the packages that carry exactly that text (whitespace aside). Where a package ships several (FFmpeg: GPL 2, GPL 3, LGPL 2.1, LGPL 3; xz: several) all are printed.\n")
n = 0
for t, labels in texts.values():
    n += 1
    w("### Text %d\n" % n)
    w("Used by: " + ", ".join(sorted(labels)) + "\n")
    fc = fence(t)
    w(fc + "text\n" + t + "\n" + fc + "\n")
if nofile:
    w("### Packages whose Homebrew folder carries no licence file\n")
    w("No text could be copied for: %s. See their upstream pages above; no text is invented here.\n" % ", ".join(nofile))
    print("WARNING: no licence text for: " + ", ".join(nofile), file=sys.stderr)
open(os.path.join(out_dir, "THIRD-PARTY-FFMPEG.md"), "w", encoding="utf-8").write("\n".join(o))

# ---- SOURCE-OFFER.md ---------------------------------------------------------------------------------------------------------
tag = "v" + version
rel = OWNER + "/releases/tag/" + tag
s = []
w = s.append
w("# Written offer of source code\n")
w("<!-- Generated by tools/ffmpeg-notices.sh from the Homebrew packages the app was built with. Do not edit by hand. -->\n")
w("The macOS app of matterless %s contains free software libraries under the GNU General Public License and the GNU Lesser General Public License (listed in `THIRD-PARTY-FFMPEG.md`). "
  "This is the written offer GPL-3.0 section 6 (and LGPL-2.1 section 6) ask for.\n" % version)
w("## What you can get\n")
w("- **matterless itself** (GPL-3.0-or-later): this repository at the tag of the release, %s/tree/%s (archive: %s/archive/refs/tags/%s.tar.gz). The build scripts (`tools/bundle-macos.sh`, `tools/sign-macos.sh`) and the release workflow are in it.\n" % (OWNER, tag, OWNER, tag))
w("- **The corresponding source of every library below**, exactly the versions in the app: attached to the release page %s as `matterless-%s-third-party-sources.tar`. It holds the source archives named in the table (each checked against the sha256 shown) and, in the folder `formulae/`, each Homebrew formula (`<package>.rb`, checked against the sha256 shown), which is part of the source because it carries build flags and patches. "
  "The same archives are at the upstream addresses in the table.\n" % (rel, version))
w("- **Basis and duration.** The app is distributed by download from that release page, with the source offered from the same page: that is GPL-3.0 section 6(d), and the source stays available there for as long as the app is distributed from there. "
  "As a fallback this is also a written offer in the sense of section 6(b), valid for at least three years from the date of the release or for as long as the app is distributed, whichever is longer. "
  "If anything is missing from the release page, open an issue at %s/issues or write to the author (github.com/tjdownes) and the source will be sent to you for no more than the cost of doing so. "
  "If a release is ever removed or recreated, the source archive is kept and re-attached.\n" % OWNER)
w("This offer applies to anyone who received the app from the release page, from the dmg, or from a copy of either. This is engineering wording, not legal advice.\n")
w("## Sources of the bundled libraries\n")
w("Homebrew builds each library from the upstream source named by its formula; the formula may add patches, so the formula file (path in `Homebrew/homebrew-core`, sha256 of the version used) is part of the source. "
  "The formulae are in the source tarball (`formulae/`); `https://github.com/Homebrew/homebrew-core/blob/HEAD/<path>` and the history of that file are extra references.\n")
w("| Package | Version | Upstream source | Checksum | Homebrew formula (path, sha256) |\n|---|---|---|---|---|")
for f, p in pkgs.items():
    url, ck, _ = source(p)
    w("| %s | %s | %s | `%s` | `%s`, `%s` |" % (f, p["version"], url, ck.split()[-1] if ck.startswith("sha256") else ck, p["formula"], p["fsha"]))
w("")
w("For x264 the source is the git revision shown; the other rows are release tarballs, and the checksum is a sha256.\n")
w("### FFmpeg\n")
w("FFmpeg %s: the tarball above, or the git tag `n%s` of https://git.ffmpeg.org/ffmpeg.git. It was configured with:\n" % (ffver, ffver))
w("```text\n%s\n```\n" % conf)
w("## Rebuilding or replacing the libraries\n")
w("The libraries in the app are signed together with the app (Developer ID, hardened runtime, library validation: the helper only loads libraries signed by the same developer). "
  "Replacing one invalidates that signature, and macOS then refuses to start the helper, so video stops working (the rest of the app is unaffected). You have two ways:\n")
w("1. **Build the app yourself** with your own versions: install Homebrew, `brew install ffmpeg pkgconf` (or build FFmpeg from the source above and point `PKG_CONFIG_PATH` at it), clone the matterless repository at the release tag, and run `PKG_CONFIG_PATH=/opt/homebrew/opt/ffmpeg/lib/pkgconfig tools/bundle-macos.sh`. It writes `target/bundle/matterless.app` signed ad hoc with the libraries it found. Needs Apple silicon, Rust and the Xcode command line tools.\n")
w("2. **Change the app you have**: replace the file in `matterless.app/Contents/Frameworks` with your build (same file name and compatible interface), then sign again with your own identity, ad hoc is `codesign --force --sign - FILE` for each library, then `video-helper`, then `matterless`, then the app, as `tools/bundle-macos.sh` does (ad hoc signatures carry no hardened runtime, so macOS accepts the libraries; the app is then no longer notarized and macOS asks you to allow it once under System Settings, Privacy and Security).\n")
w("This is not legal advice: the licences themselves (`THIRD-PARTY-FFMPEG.md`, `LICENSE`) are what binds.\n")
open(os.path.join(out_dir, "SOURCE-OFFER.md"), "w", encoding="utf-8").write("\n".join(s))
print("%d packages, %d libraries, %d distinct licence texts, ffmpeg %s (%s)" % (len(pkgs), len(libs), len(texts), ffver, ff_lic))
PY
