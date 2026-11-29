#!/bin/sh
# Export a clean tree for the public repository (B97). Nothing is published by this script.
#
#   bin/make-public-tree.sh <empty-or-new-dir> [--verify]
#
# The export is an ALLOWLIST of tracked/new-but-not-ignored files: the crates and the build
# and packaging files, plus the docs for users. Everything else stays out: the planning files
# (PLAN, DECISIONS, LOG, AGENTS, CHARTER, NOTES), briefs/, handbacks/, notes/, logs/, reference/,
# vm/, design/, tools/, .claude/, .lanes/, measure/, screenshots, *.sav, and the internal bin/
# scripts. Then it
#   * drops the tools/ members from the workspace Cargo.toml and prunes Cargo.lock,
#   * rewrites the owner's personal words (from a local words file, see below) to "the owner",
#   * checks the result: no forbidden path, no home paths, e-mail addresses, IP addresses,
#     key or token patterns, no personal word from the words file, detect-secrets (when
#     installed: `pip install detect-secrets`, or set DETECT_SECRETS=/path/to/detect-secrets)
#     and gitleaks (`gitleaks detect --no-git`, or set GITLEAKS=/path/to/gitleaks),
#   * with --verify: builds the exported tree's tests (cargo check --tests, offline, in an 8 GB scope).
# Exit status is 1 when any check finds something.
set -eu
cd "$(dirname "$0")/.."
SRC=$PWD
DEST=${1:-}
VERIFY=0
[ "${2:-}" = "--verify" ] && VERIFY=1
[ -n "$DEST" ] || { echo "usage: $0 <dir> [--verify]" >&2; exit 2; }
mkdir -p "$DEST"
DEST=$(CDPATH= cd -- "$DEST" && pwd)
if [ -n "$(ls -A "$DEST")" ]; then
    echo "refusing to export into a non-empty directory: $DEST" >&2
    exit 2
fi
case "$DEST" in "$SRC"|"$SRC"/*) echo "export outside the source tree" >&2; exit 2 ;; esac

# --------------------------------------------------------------------- the allowlist
INCLUDE="crates assets plasma gnome-extension packaging .github docs/windows-signing.md docs/RELEASING.md docs/screenshots
install.sh uninstall.sh README.md CHANGELOG.md LICENSE Cargo.toml Cargo.lock
bin/build-windows.sh bin/build-installer.sh bin/package-linux.sh bin/make-public-tree.sh"

LIST=$(mktemp)
PATTERNS=$(mktemp)
GLREPORT=$(mktemp)
trap 'rm -f "$LIST" "$PATTERNS" "$GLREPORT"' EXIT INT TERM
# shellcheck disable=SC2086
git ls-files -co --exclude-standard -z -- $INCLUDE > "$LIST"
# Copy (skip anything that looks like a save, a screenshot dump or build output).
tr '\0' '\n' < "$LIST" | while IFS= read -r f; do
    case "$f" in
        *.sav|*.sav.*|*.bak|*.orig|*.log|*.ppm|*/target/*|*/dist/*) continue ;;
    esac
    [ -f "$f" ] || continue
    mkdir -p "$DEST/$(dirname "$f")"
    cp -p "$f" "$DEST/$f"
done

cat > "$DEST/.gitignore" <<'EOF'
target/
target-*/
dist/
.xwin-cache/
*.sav
*.sav.*
EOF

# --------------------------------------------------------------------- workspace
# tools/ is not exported: drop its members, then let cargo prune the lock file (offline).
perl -0pi -e 's/, "tools\/[^"]*"//g; s/"tools\/[^"]*", //g' "$DEST/Cargo.toml"
if grep -q 'tools/' "$DEST/Cargo.toml"; then echo "tools/ members are still in Cargo.toml" >&2; exit 1; fi
( cd "$DEST" && PATH="$HOME/.cargo/bin:$PATH" cargo metadata --offline --format-version 1 >/dev/null )

# --------------------------------------------------------------------- scrub
# The owner's personal words (first name, home town, handles, e-mail fragments) live OUTSIDE the
# repo so this script never publishes them itself: one extended regex per line, blank lines and
# '#' comments ignored, in $CITYLIVE_SCRUB_WORDS (default ~/.config/citylive/scrub-words.txt).
# Without that file the export is refused rather than published unscanned.
WORDS=${CITYLIVE_SCRUB_WORDS:-$HOME/.config/citylive/scrub-words.txt}
if [ ! -r "$WORDS" ]; then
    echo "FINDING: scrub words file $WORDS is missing; refusing to export without the personal-word checks" >&2
    exit 1
fi
grep -v -e '^[[:space:]]*#' -e '^[[:space:]]*$' "$WORDS" > "$PATTERNS"
if [ ! -s "$PATTERNS" ]; then
    echo "FINDING: scrub words file $WORDS holds no patterns; refusing to export unscanned" >&2
    exit 1
fi
# Any text that names the owner, his home town or his machines says "the owner" instead.
find "$DEST" -type f \( -name '*.rs' -o -name '*.cpp' -o -name '*.h' -o -name '*.md' -o -name '*.sh' -o -name '*.toml' \
    -o -name '*.js' -o -name '*.json' -o -name '*.yml' -o -name '*.nsi' -o -name '*.txt' -o -name '*.qml' -o -name '*.cjs' \) -print0 \
    | xargs -0 -r perl -e '
        my $words = shift @ARGV;
        open my $wf, "<", $words or die "$words: $!";
        my @pat;
        while (my $l = <$wf>) { chomp $l; next if $l =~ /^\s*(#|$)/; push @pat, $l; }
        close $wf;
        for my $f (@ARGV) {
            open my $in, "<", $f or next;
            my $text = do { local $/; <$in> };
            close $in;
            my $orig = $text;
            for my $p (@pat) {
                $text =~ s/$p/do { substr($&, -2) eq "\x27s" ? "the owner\x27s" : "the owner" }/ge;
            }
            next if $text eq $orig;
            open my $out, ">", $f or die "$f: $!";
            print $out $text;
            close $out;
        }
    ' "$WORDS"

# --------------------------------------------------------------------- checks
FAIL=0
bad() { echo "FINDING: $*"; FAIL=1; }

echo "== forbidden paths"
for p in PLAN.md DECISIONS.md LOG.md AGENTS.md CHARTER.md NOTES.md FIRST-PROMPT.txt briefs handbacks notes logs reference vm \
         design tools measure .claude .lanes .builder-session target dist; do
    [ -e "$DEST/$p" ] && bad "$p is in the export"
done
for b in tell-builder.sh go-usage.sh deploy-desktop.sh start-iso-planner.sh watch.py screen-check.sh measure.sh env.sh env.fish; do
    [ -e "$DEST/bin/$b" ] && bad "bin/$b is in the export"
done
if [ -n "$(find "$DEST" \( -name '*.sav' -o -name '*.sav.*' -o \( -name '*.png' -a ! -path '*/docs/screenshots/*' \) -o -name '*.jpg' -o -name '*.ppm' -o -name '*.log' \) -print -quit)" ]; then
    find "$DEST" \( -name '*.sav' -o -name '*.sav.*' -o \( -name '*.png' -a ! -path '*/docs/screenshots/*' \) -o -name '*.jpg' -o -name '*.ppm' -o -name '*.log' \) -print | while read -r f; do echo "FINDING: unexpected file $f"; done
    FAIL=1
fi

echo "== personal words"
# Report only the file and line of a hit: the words themselves must never reach a log or a screen.
HITS=$(grep -rIniE -f "$PATTERNS" "$DEST" --exclude-dir=.git --exclude=Cargo.lock 2>/dev/null | cut -d: -f1,2 | head -n 20)
if [ -n "$HITS" ]; then
    printf '%s\n' "$HITS"
    bad "a personal word from $WORDS is in the export"
fi

echo "== text greps"
# Known harmless strings: documentation-style fixtures, the GNOME extension id, a version resource,
# loopback/VM addresses that the updater's own tests use, and the public UK government fixture files.
ALLOW='noreply\.github\.com|/home/user/|C:/Users/N/|c:\\users\\n\\|"1\.2\.3\.4"|"5\.6\.7\.8"|"9\.9\.9\.9"|"8\.8\.4\.4"|citylive-iso@citylive\.org|version="1\.0\.0\.0"|127\.0\.0\.1|10\.0\.2\.2|192\.168\.122\.1|192\.168\.1\.10|\[::1\]|/crates/fuelprice/fixtures/'
G() { # G label pattern [extra grep args]
    label=$1; pat=$2; shift 2
    if grep -rIniE "$@" -e "$pat" "$DEST" --exclude-dir=.git --exclude=Cargo.lock --exclude=make-public-tree.sh 2>/dev/null \
        | grep -vE "$ALLOW" | head -n 20 | grep .; then
        bad "$label"
    fi
}
G "home paths and LAN addresses" '/home/[a-z]{2,}|/Users/[A-Za-z]{2,}|C:\\\\Users\\\\[A-Za-z]{2,}|192\.168\.[0-9]+\.[0-9]+'
G "e-mail addresses" '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}' --exclude-dir=gnome-extension
G "IPv4 addresses" '(^|[^0-9.])((25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])([^0-9.]|$)' --exclude=installer.nsi
G "key, token or secret patterns" 'AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|gho_[A-Za-z0-9]{30,}|xox[baprs]-[A-Za-z0-9-]{10,}|sk-[A-Za-z0-9]{20,}|-----BEGIN [A-Z ]*PRIVATE KEY|AIza[0-9A-Za-z_-]{35}|api[_-]?key *[:=] *["'"'"'][A-Za-z0-9]{16,}|secret *[:=] *["'"'"'][A-Za-z0-9]{16,}|password *[:=] *["'"'"'][^"'"'"']+'
G "AI attribution" 'co-authored-by|claude-session|generated (with|by) (claude|an? ai|chatgpt|gpt|copilot)|🤖|anthropic|openai|chatgpt'

echo "== detect-secrets"
DS=${DETECT_SECRETS:-$(command -v detect-secrets || true)}
if [ -n "$DS" ]; then
    OUT=$(cd "$DEST" && "$DS" scan --all-files --exclude-files 'Cargo\.lock|\.nsi$' 2>/dev/null)
    COUNT=$(printf '%s' "$OUT" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(sum(len(v) for v in d["results"].values()))')
    echo "detect-secrets: $COUNT finding(s)"
    if [ "$COUNT" != 0 ]; then
        printf '%s' "$OUT" | python3 -c 'import json,sys
d=json.load(sys.stdin)
for f,v in d["results"].items():
    for s in v: print("FINDING:", f, s["line_number"], s["type"])'
        FAIL=1
    fi
else
    echo "detect-secrets not installed (pip install detect-secrets); skipped"
fi

echo "== gitleaks"
GL=${GITLEAKS:-$(command -v gitleaks || true)}
if [ -n "$GL" ]; then
    ( cd "$DEST" && "$GL" detect --no-git -s . --no-banner --redact --exit-code 0 -f json -r "$GLREPORT" >/dev/null 2>&1 ) || true
    COUNT=$(python3 -c 'import json,sys; print(len(json.load(open(sys.argv[1])) or []))' "$GLREPORT" 2>/dev/null || echo 0)
    echo "gitleaks: $COUNT finding(s)"
    if [ "$COUNT" != 0 ]; then
        python3 -c 'import json,sys
for f in json.load(open(sys.argv[1])) or []:
    print("FINDING:", f.get("File"), f.get("StartLine"), f.get("RuleID"))' "$GLREPORT"
        FAIL=1
    fi
else
    bad "gitleaks is not installed: the secret scan did not run"
fi

if [ "$VERIFY" = 1 ]; then
    echo "== building the exported tree's tests (cargo check --tests, offline)"
    ( cd "$DEST" && systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -p CPUQuota=400% \
        env PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$SRC/target-export}" \
        cargo check --offline --tests --workspace --exclude present_gnome ) || { echo "FINDING: the exported tree does not build"; FAIL=1; }
fi

COUNT=$(find "$DEST" -type f | wc -l)
echo "== exported $COUNT files to $DEST"
if [ "$FAIL" = 0 ]; then echo "== clean: zero findings"; else echo "== FINDINGS above"; fi
exit "$FAIL"
