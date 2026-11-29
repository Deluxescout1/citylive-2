#!/bin/sh
# B239: lay out an apt and an rpm repository for GitHub Pages, so .deb and .rpm
# installs update through their package manager. Files only: nothing is
# uploaded or published here (publishing needs the owner's OK; see README.md).
#
#   packaging/repo/build-repo.sh DIST SITE [BASE_URL]
#
# DIST: folder with citylive-2_*_amd64.deb and citylive-2-*.x86_64.rpm files
#       (every version that should stay installable; the newest wins).
# SITE: output folder (the Pages branch's content); rebuilt from scratch.
# BASE_URL: where SITE will be served (default https://deluxescout1.github.io/citylive-2).
#
# Signing: with SIGN_KEY=<gpg key id> the apt Release file is signed (InRelease,
# Release.gpg), the rpm repodata too, and the public key is exported as
# citylive-2.gpg / citylive-2.asc. Without it the repos are unsigned and the
# client snippets need [trusted=yes] / gpgcheck=0 (fine for a test, not for users).
#
# Needs: dpkg-scanpackages (dpkg-dev), gzip, sha256sum, md5sum; createrepo_c for
# the rpm metadata (without it the rpm folder is laid out and the command to
# finish it is printed).
set -eu
DIST=$1; SITE=$2; BASE=${3:-https://deluxescout1.github.io/citylive-2}
command -v dpkg-scanpackages >/dev/null || { echo "need dpkg-scanpackages (dpkg-dev)" >&2; exit 1; }
rm -rf "$SITE"; mkdir -p "$SITE"
SITE=$(cd "$SITE" && pwd); DIST=$(cd "$DIST" && pwd)
KEY=${SIGN_KEY:-}

# ------------------------------------------------------------------ apt
A="$SITE/apt"
mkdir -p "$A/pool/main/c/citylive-2" "$A/dists/stable/main/binary-amd64"
n=0
for d in "$DIST"/citylive-2_*_amd64.deb; do
    [ -f "$d" ] || continue
    cp "$d" "$A/pool/main/c/citylive-2/"; n=$((n + 1))
done
( cd "$A" && dpkg-scanpackages --multiversion --arch amd64 pool > dists/stable/main/binary-amd64/Packages 2>/dev/null )
gzip -9nk "$A/dists/stable/main/binary-amd64/Packages"
cat > "$A/dists/stable/main/binary-amd64/Release" <<R
Archive: stable
Component: main
Origin: Citylive 2
Label: Citylive 2
Architecture: amd64
R
{
    echo "Origin: Citylive 2"
    echo "Label: Citylive 2"
    echo "Suite: stable"
    echo "Codename: stable"
    echo "Date: $(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S UTC')"
    echo "Architectures: amd64"
    echo "Components: main"
    echo "Description: Citylive 2 live wallpaper"
    for sum in MD5Sum:md5sum SHA256:sha256sum; do
        echo "${sum%%:*}:"
        ( cd "$A/dists/stable" && for f in main/binary-amd64/Packages main/binary-amd64/Packages.gz main/binary-amd64/Release; do
            printf ' %s %16d %s\n' "$(${sum#*:} "$f" | cut -d' ' -f1)" "$(wc -c < "$f")" "$f"
        done )
    done
} > "$A/dists/stable/Release"
if [ -n "$KEY" ]; then
    gpg --batch --yes --default-key "$KEY" --clearsign -o "$A/dists/stable/InRelease" "$A/dists/stable/Release"
    gpg --batch --yes --default-key "$KEY" -abs -o "$A/dists/stable/Release.gpg" "$A/dists/stable/Release"
    gpg --batch --yes --export "$KEY" > "$SITE/citylive-2.gpg"
    gpg --batch --yes --armor --export "$KEY" > "$SITE/citylive-2.asc"
    APT_LINE="deb [signed-by=/usr/share/keyrings/citylive-2.gpg] $BASE/apt stable main"
else
    APT_LINE="deb [trusted=yes] $BASE/apt stable main"
fi
echo "$APT_LINE" > "$A/citylive-2.list"

# ------------------------------------------------------------------ rpm
R="$SITE/rpm"
mkdir -p "$R/x86_64"
m=0
for r in "$DIST"/citylive-2-*.rpm; do
    [ -f "$r" ] || continue
    cp "$r" "$R/x86_64/"; m=$((m + 1))
done
if [ -n "$KEY" ]; then GPG="gpgcheck=1
repo_gpgcheck=1
gpgkey=$BASE/citylive-2.asc"; else GPG="gpgcheck=0
repo_gpgcheck=0"; fi
cat > "$R/citylive-2.repo" <<EOR
[citylive-2]
name=Citylive 2
baseurl=$BASE/rpm
enabled=1
$GPG
EOR
if command -v createrepo_c >/dev/null 2>&1; then
    createrepo_c --quiet "$R"
    [ -n "$KEY" ] && gpg --batch --yes --default-key "$KEY" --detach-sign --armor "$R/repodata/repomd.xml"
    RPM_NOTE="metadata: createrepo_c"
else
    RPM_NOTE="metadata NOT built (no createrepo_c here): run 'createrepo_c $R' on Fedora/openSUSE or in CI before publishing"
fi

# ------------------------------------------------------------------ index
cat > "$SITE/index.html" <<EOH
<!doctype html><meta charset="utf-8"><title>Citylive 2 packages</title>
<h1>Citylive 2 package repositories</h1>
<h2>Debian / Ubuntu</h2>
<pre>$( [ -n "$KEY" ] && echo "curl -fsSL $BASE/citylive-2.gpg | sudo tee /usr/share/keyrings/citylive-2.gpg >/dev/null" )
echo '$APT_LINE' | sudo tee /etc/apt/sources.list.d/citylive-2.list
sudo apt update && sudo apt install citylive-2</pre>
<h2>Fedora</h2>
<pre>sudo curl -fsSL -o /etc/yum.repos.d/citylive-2.repo $BASE/rpm/citylive-2.repo
sudo dnf install citylive-2</pre>
<h2>openSUSE</h2>
<pre>sudo zypper addrepo $BASE/rpm/citylive-2.repo
sudo zypper install citylive-2</pre>
<h2>Arch</h2>
<p>The AUR package <code>citylive-2</code>: <code>yay -S citylive-2</code>.</p>
EOH
touch "$SITE/.nojekyll"
echo "apt: $n .deb file(s); rpm: $m .rpm file(s) ($RPM_NOTE)"
echo "signed: $( [ -n "$KEY" ] && echo "yes ($KEY)" || echo "no (test only)")"
echo "site: $SITE"
