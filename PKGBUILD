# Maintainer: abrasion66
_variant=${SPARK_V3:+-v3}
pkgname=sparkmpv${_variant}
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
if [ -n "$_variant" ]; then
    provides=('sparkmpv')
    conflicts=('sparkmpv')
fi

build() {
    cd "$startdir"
    if [ -n "$_variant" ]; then
        export RUSTFLAGS="${RUSTFLAGS} -C target-cpu=x86-64-v3"
        cargo build --release --locked --target-dir target/v3
    else
        cargo build --release --locked
    fi
}

package() {
    cd "$startdir"
    local bin_dir="target/release"
    [ -n "$_variant" ] && bin_dir="target/v3/release"
    install -Dm755 "$bin_dir/sparkmpv" "$pkgdir/usr/bin/sparkmpv"
    install -Dm644 "assets/sparkmpv.desktop" "$pkgdir/usr/share/applications/sparkmpv.desktop"
    install -Dm644 "assets/sparkmpv.svg" "$pkgdir/usr/share/icons/hicolor/scalable/apps/sparkmpv.svg"
    if [ -d "language" ]; then
        install -d "$pkgdir/usr/share/sparkmpv/language"
        cp -r language/* "$pkgdir/usr/share/sparkmpv/language/"
    fi
}
