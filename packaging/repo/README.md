# Package repositories (B239) — prepared, not published

`build-repo.sh DIST SITE` lays out an **apt** repository (`SITE/apt`, suite `stable`, component `main`,
`amd64`) and an **rpm** repository (`SITE/rpm`, `x86_64`) plus an `index.html` with the client commands,
for GitHub Pages (`https://deluxescout1.github.io/citylive-2/`). With those, `.deb` and `.rpm` installs get
new versions through `apt upgrade` / `dnf upgrade` / `zypper update`, which is what the program tells them
to run ("v0.x.y is available: update with your package manager: …"). The AUR package updates through the
user's AUR helper and needs no repository.

Nothing is uploaded by this script. Publishing needs the owner's OK and two decisions:

1. **A signing key.** Without one the repositories are unsigned and clients must write `[trusted=yes]` /
   `gpgcheck=0`. Proposed: a dedicated `Citylive 2 packages` GPG key kept on the desktop (not on this
   server), passed as `SIGN_KEY=<id>`; its public half is published as `citylive-2.gpg` / `.asc`.
2. **Where it runs.** Either the release workflow (CI builds the .deb/.rpm, runs this, pushes `gh-pages`),
   or by hand on the desktop after a release. CI also has `createrepo_c` for the rpm metadata, which this
   server does not.

Tested here (B239): the apt half with two versions of the .deb, read by `apt-get` in a sandbox (no root,
`file://` source): `apt-cache policy citylive-2` lists both and picks the newer as the candidate.
