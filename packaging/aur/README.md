# AUR release checklist (`essencia-desktop-bin`)

Steps to bump the AUR `-bin` package after a GitHub Release publishes its
unified `SHA256SUMS`. The in-tree `PKGBUILD` / `.SRCINFO` here are the source of
truth for the AUR repo — copy them, never hand-edit the AUR copy.

Files:

- `PKGBUILD` — `-bin` recipe installing from the published
  `essencia-<version>-linux-x86_64.tar.gz` release asset.
- `.SRCINFO` — generated from `PKGBUILD`; must be committed alongside it.
- `update-pkgbuild.sh` — rewrites `pkgver` / `pkgrel` / `sha256sums` in place.

## 1. Bump the in-tree recipe

Feed the release `SHA256SUMS` (downloaded from the GitHub Release) so the
digest for `essencia-<version>-linux-x86_64.tar.gz` is taken from the published
checksums instead of retyped:

```sh
packaging/aur/update-pkgbuild.sh --version 0.1.2 --checksums-file SHA256SUMS
# or a single digest: --sha256 <64-hex> ; --pkgrel <n> defaults to 1
```

`update-pkgbuild.sh` rejects malformed versions/digests and regenerates
`.SRCINFO` when `makepkg` is available. Without `makepkg` it warns and leaves
`.SRCINFO` stale — step 2 then matters.

**Never push `sha256sums=('SKIP')` to the AUR**; AUR rejects it and it defeats
source verification.

## 2. Regenerate `.SRCINFO`

```sh
cd packaging/aur
makepkg --printsrcinfo > .SRCINFO
```

`.SRCINFO` and `PKGBUILD` must agree; a mismatch is the usual cause of an AUR
`.SRCINFO`-out-of-date rejection.

## 3. Verify locally

```sh
updpkgsums                                  # recompute sha256sums from sources
makepkg --printsrcinfo > .SRCINFO           # keep .SRCINFO in sync after that
makepkg -f --noconfirm                      # build; installs to $pkgdir only
namcap PKGBUILD .SRCINFO                    # dependency/metadata lint
```

`updpkgsums` rewrites `sha256sums` in place — re-run
`makepkg --printsrcinfo > .SRCINFO` afterwards and diff `PKGBUILD` against the
expected version. `namcap` warnings about `!strip` / `!debug` are expected for a
prebuilt `-bin` package.

## 4. Publish

```sh
cp PKGBUILD .SRCINFO /path/to/aur-essencia-desktop-bin/
cd /path/to/aur-essencia-desktop-bin
git add PKGBUILD .SRCINFO
git commit -m "essencia-desktop-bin: update to 0.1.2"
git push
```

Push to the AUR repo only — the AUR accepts commits, not tags. A new `pkgver`
starts at `pkgrel=1`; bump `pkgrel` only when re-releasing the same `pkgver`
(Arch `pkgrel` rules).
