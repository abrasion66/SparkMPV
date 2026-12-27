# Maintainer: abrasion66
_variant=${SPARK_V3:+-v3}
pkgname=sparkmpv${_variant}
pkgver=1.0.0
pkgrel=1
pkgdesc="Fast, lightweight, keyboard-driven media player for Linux built with Rust, egui, and libmpv"
arch=('x86_64')
url="https://github.com/abrasion66/SparkMPV"
license=('MIT')
depends=('mpv' 'libgl' 'libxkbcommon' 'wayland')
optdepends=(
    'pipewire-pulse: real-time audio VU meter capture'
    'pulseaudio-utils: alternative audio VU meter capture'
    'ffmpeg: automatic skip A/V fingerprinting and embedded album art extraction'
)
makedepends=('cargo' 'gcc')
if [ -n "$_variant" ]; then
    provides=('sparkmpv')
    conflicts=('sparkmpv')
fi

prepare() {
    mkdir -p "$srcdir/app"
    cp -r "$startdir/Cargo.toml" "$startdir/Cargo.lock" "$startdir/build.rs" "$startdir/src" "$startdir/assets" "$srcdir/app/"
}

build() {
    cd "$srcdir/app"
    if [ -n "$_variant" ]; then
        export RUSTFLAGS="${RUSTFLAGS} -C target-cpu=x86-64-v3"
    fi
    cargo build --release --locked
}

package() {
    cd "$srcdir/app"
    install -Dm755 "target/release/sparkmpv" "$pkgdir/usr/bin/sparkmpv"
    install -Dm644 "assets/sparkmpv.desktop" "$pkgdir/usr/share/applications/sparkmpv.desktop"
    install -Dm644 "assets/sparkmpv.svg" "$pkgdir/usr/share/icons/hicolor/scalable/apps/sparkmpv.svg"
    if [ -d "src/language" ]; then
        install -d "$pkgdir/usr/share/sparkmpv/language"
        cp -r src/language/* "$pkgdir/usr/share/sparkmpv/language/"
    fi
    if [ -d "src/theme" ]; then
        install -d "$pkgdir/usr/share/sparkmpv/theme"
        cp -r src/theme/* "$pkgdir/usr/share/sparkmpv/theme/"
    fi
}
