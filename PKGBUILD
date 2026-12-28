pkgname=pakt
pkgver=0.1.0
pkgrel=1
pkgdesc='Tiny declarative package-set manager for Arch Linux (pacman stays authoritative)'
arch=('x86_64')
url='https://localhost/pakt'
license=('MIT')
depends=('pacman')
makedepends=('cargo')
options=('!debug')
source=()
sha256sums=()

build() {
  cd "$startdir"
  cargo build --release --offline
}

package() {
  install -Dm755 "$startdir/target/release/pakt" "$pkgdir/usr/bin/pakt"
  install -Dm644 "$startdir/README.md" "$pkgdir/usr/share/doc/pakt/README.md"

  install -d "$pkgdir/usr/share/bash-completion/completions"
  "$startdir/target/release/pakt" completions bash > "$pkgdir/usr/share/bash-completion/completions/pakt"
  install -d "$pkgdir/usr/share/zsh/site-functions"
  "$startdir/target/release/pakt" completions zsh > "$pkgdir/usr/share/zsh/site-functions/_pakt"
  install -d "$pkgdir/usr/share/fish/vendor_completions.d"
  "$startdir/target/release/pakt" completions fish > "$pkgdir/usr/share/fish/vendor_completions.d/pakt.fish"
}
