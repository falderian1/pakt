pkgname=pakt
pkgver=0.2.0
pkgrel=1
pkgdesc='Tiny declarative package-set manager for Arch Linux (pacman stays authoritative)'
arch=('any')
url='https://localhost/pakt'
license=('MIT')
depends=('pacman' 'python')
install=pakt.install
source=()
sha256sums=()

package() {
  install -Dm755 "$startdir/pakt" "$pkgdir/usr/bin/pakt"
  install -Dm644 "$startdir/README.md" "$pkgdir/usr/share/doc/pakt/README.md"
  install -Dm644 "$startdir/docs/pakt-cheatsheet.html" \
    "$pkgdir/usr/share/doc/pakt/pakt-cheatsheet.html"

  install -d "$pkgdir/usr/share/bash-completion/completions"
  python3 "$startdir/pakt" completions bash > "$pkgdir/usr/share/bash-completion/completions/pakt"
}
