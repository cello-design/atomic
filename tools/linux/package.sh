#!/usr/bin/env bash
# Builds the Linux downloads: tools/linux/package.sh [output folder, default out/linux]
# Needs Docker and nothing else. Set ATOMIC_CPUS to use fewer cores, and ATOMIC_CACHE to keep
# Cargo's files somewhere other than target/linux. ATOMIC_TEST=1 runs the unit tests first.
#
# Makes an AppImage, a .tar.gz with the same files, and SHA256SUMS.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)

if [ "${1:-}" != --inside ]; then
  OUT=${1:-$ROOT/out/linux}
  CACHE=${ATOMIC_CACHE:-$ROOT/target/linux}
  mkdir -p "$OUT" "$CACHE/cargo" "$CACHE/target"
  docker build -t atomic-linux-build - < "$ROOT/tools/linux/Dockerfile"
  exec docker run --rm --init --user "$(id -u):$(id -g)" --cpus "${ATOMIC_CPUS:-$(nproc)}" --cpu-shares 256 \
    -v "$ROOT:/src:ro" -v "$(cd "$OUT" && pwd):/out" -v "$(cd "$CACHE" && pwd):/cache" -e ATOMIC_TEST --tmpfs /tmp:exec \
    atomic-linux-build bash /src/tools/linux/package.sh --inside
fi

# From here on this runs in the container.
export HOME=/cache/home CARGO_HOME=/cache/cargo CARGO_TARGET_DIR=/cache/target
mkdir -p "$HOME"
git config --global --add safe.directory /src
cd /src
[ "${ATOMIC_TEST:-}" != 1 ] || cargo test --locked
cargo build --release --locked
BIN=$CARGO_TARGET_DIR/release/atomic
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ID=design.cello.atomic

# The point of the old container: nothing newer than Ubuntu 22.04's glibc may be needed.
NEWEST=$(objdump -T "$BIN" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)
[ "$(printf '%s\nGLIBC_2.35\n' "$NEWEST" | sort -V | tail -1)" = GLIBC_2.35 ] || { echo "needs $NEWEST" >&2; exit 1; }
echo "needs $NEWEST or newer; links $(objdump -p "$BIN" | awk '/NEEDED/{printf "%s ", $2}')"

WORK=$(mktemp -d)
cargo fetch --locked  # the license list covers every system
python3 tools/licenses.py "$WORK/LICENSES.txt"

# .tar.gz: one folder, laid out so a distribution can repackage it.
NAME=atomic-$VERSION-x86_64-unknown-linux-gnu
DIR=$WORK/$NAME
install -Dm755 "$BIN" "$DIR/atomic"
install -Dm644 tools/linux/$ID.desktop "$DIR/$ID.desktop"
install -Dm644 assets/brand/Atomic-chromatic-tile.svg "$DIR/$ID.svg"
rsvg-convert -w 256 -h 256 assets/brand/Atomic-chromatic-tile.svg -o "$DIR/$ID.png"
install -Dm644 tools/linux/README.txt "$DIR/README.txt"
install -Dm644 LICENSE "$DIR/LICENSE"
install -Dm644 "$WORK/LICENSES.txt" "$DIR/THIRD_PARTY_LICENSES.txt"
mkdir -p "$DIR/docs" && cp -r docs/manual "$DIR/docs/manual"
desktop-file-validate "$DIR/$ID.desktop"
EPOCH=$(git log -1 --format=%ct 2>/dev/null || echo 0)
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$EPOCH" -C "$WORK" -cf - "$NAME" | gzip -9n > "/out/$NAME.tar.gz"

# AppImage: the same files where AppImage tools look for them. Nothing else is bundled.
APP=$WORK/AppDir
install -Dm755 "$BIN" "$APP/usr/bin/atomic"
install -Dm644 "$DIR/$ID.desktop" "$APP/usr/share/applications/$ID.desktop"
install -Dm644 "$DIR/$ID.svg" "$APP/usr/share/icons/hicolor/scalable/apps/$ID.svg"
install -Dm644 "$DIR/$ID.png" "$APP/usr/share/icons/hicolor/256x256/apps/$ID.png"
install -Dm644 LICENSE "$APP/usr/share/doc/atomic/LICENSE"
{ cat "$WORK/LICENSES.txt" tools/linux/APPIMAGE-RUNTIME.txt; } > "$APP/usr/share/doc/atomic/THIRD_PARTY_LICENSES.txt"
mkdir -p "$APP/docs" && cp -r docs/manual "$APP/docs/manual"
ln -s usr/bin/atomic "$APP/AppRun"
ln -s usr/share/applications/$ID.desktop "$APP/$ID.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/$ID.png "$APP/$ID.png"
ln -s $ID.png "$APP/.DirIcon"
IMAGE=atomic-$VERSION-x86_64-linux.AppImage
SOURCE_DATE_EPOCH=$EPOCH ARCH=x86_64 VERSION=$VERSION /opt/appimagetool --appimage-extract-and-run --no-appstream \
  --runtime-file /opt/runtime "$APP" "/out/$IMAGE"
chmod 755 "/out/$IMAGE"

cd /out
sha256sum "$NAME.tar.gz" "$IMAGE" > SHA256SUMS
ls -l /out
