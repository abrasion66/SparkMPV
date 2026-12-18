# Maintainer: abrasion66
pkgname=sparkmpv
pkgver=0.2.0_alpha
pkgrel=1
pkgdesc="Fast, lightweight, keyboard-driven media player for Linux built with Rust, egui, and libmpv"
arch=('x86_64')
url="https://github.com"
license=('MIT')
depends=('mpv' 'libgl' 'libxkbcommon')
optdepends=(
    'pipewire-pulse: real-time audio VU meter capture'
    'pulseaudio-utils: alternative audio VU meter capture'
)
makedepends=('cargo')

build() {
    cd "$startdir"
    cargo build --release
}

package() {
    cd "$startdir"
    install -Dm755 "target/release/sparkmpv" "$pkgdir/usr/bin/sparkmpv"
    install -Dm644 "assets/sparkmpv.desktop" "$pkgdir/usr/share/applications/sparkmpv.desktop"
    install -Dm644 "assets/sparkmpv.svg" "$pkgdir/usr/share/icons/hicolor/scalable/apps/sparkmpv.svg"
    if [ -d "language" ]; then
        install -d "$pkgdir/usr/share/sparkmpv/language"
        cp -r language/* "$pkgdir/usr/share/sparkmpv/language/"
    fi
}
