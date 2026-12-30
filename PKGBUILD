# Local package: builds the checkout this file lives in.
#
#   makepkg -si
#
# The release workflow builds this same file on tag push and publishes the
# resulting .pkg.tar.zst plus a <repo>.json manifest. pakt installs that
# prebuilt archive with `bin:<manifest-url>` (no compiler on the host).

pkgname=pakt
pkgver=0.2.0
pkgrel=2
pkgdesc='Tiny declarative package-set manager for Arch Linux (pacman stays authoritative)'
arch=('any')
url='https://github.com/falderian1/pakt'
license=('MIT')
depends=('pacman' 'python')
install=pakt.install
source=()
sha256sums=()

if [[ -z ${BUILDDIR:-} || $BUILDDIR == "$startdir" ]]; then
  BUILDDIR="$startdir/target/makepkg"
fi

package() {
  install -Dm755 "$startdir/pakt" "$pkgdir/usr/bin/pakt"
  install -d "$pkgdir/usr/lib/pakt"
  cp -a "$startdir/paktlib" "$pkgdir/usr/lib/pakt/"
  find "$pkgdir/usr/lib/pakt" -name '__pycache__' -type d -prune -exec rm -rf {} +
  install -Dm644 "$startdir/README.md" "$pkgdir/usr/share/doc/pakt/README.md"
  install -Dm644 "$startdir/docs/pakt-cheatsheet.html" \
    "$pkgdir/usr/share/doc/pakt/pakt-cheatsheet.html"

  install -d "$pkgdir/usr/share/bash-completion/completions"
  python3 "$startdir/pakt" completions bash > "$pkgdir/usr/share/bash-completion/completions/pakt"
}
