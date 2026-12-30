# Maintainer: local build
# Prebuilt package: installs the GitHub release archive built by GitHub Actions.
# Source build recipe lives in PKGBUILD.source:
#
#   makepkg -si -p PKGBUILD.source

pkgname=pakt
pkgver=0.2.0
pkgrel=2
pkgdesc='Tiny declarative package-set manager for Arch Linux (pacman stays authoritative) (prebuilt)'
arch=('any')
url='https://github.com/falderian1/pakt'
license=('MIT')
depends=('pacman' 'python')
install=pakt.install
options=('!strip' '!debug')

_asset="pakt-$pkgver-any.tar.gz"
_url="https://github.com/falderian1/pakt/releases/download/v$pkgver"
source=("$_url/$_asset" "$_url/$_asset.sha256")
sha256sums=('SKIP' 'SKIP')

prepare() {
  cd "$srcdir"
  sha256sum -c "$_asset.sha256"
}

package() {
  cp -a "$srcdir/${_asset%.tar.gz}/." "$pkgdir/"
}
