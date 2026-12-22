#!/bin/bash
# Builds the universal macOS app on Linux and puts it in updates/, where
# installed copies of Clawd look for new versions. Bump the version in
# src-tauri/Cargo.toml and src-tauri/tauri.conf.json first, then commit and push.
#
# Needs: rustup, clang, lld-18, llvm-18, python3 with pip, zip
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
CACHE=${CLAWD_CACHE:-$HOME/.cache/clawd-build}
SIGN=$CACHE/apple-codesign-0.29.0-x86_64-unknown-linux-musl/rcodesign
VERSION=$(grep -m1 '^version' "$ROOT/src-tauri/Cargo.toml" | cut -d'"' -f2)
grep -q "\"version\": \"$VERSION\"" "$ROOT/src-tauri/tauri.conf.json" || { echo "versions differ"; exit 1; }

export SDKROOT=$CACHE/sdk
mkdir -p "$SDKROOT/usr/lib"
rustup target add aarch64-apple-darwin x86_64-apple-darwin
if [ ! -x "$SIGN" ]; then
  curl -fsSL "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign%2F0.29.0/apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz" | tar xz -C "$CACHE"
fi
if [ ! -f "$SDKROOT/usr/lib/libSystem.tbd" ]; then
  python3 -c 'import ziglang' 2>/dev/null || pip install -q ziglang
  python3 - "$SDKROOT/usr/lib" <<'PY'
import os, re, sys, ziglang
text = open(os.path.join(os.path.dirname(ziglang.__file__), "lib/libc/darwin/libSystem.tbd")).read()
text = re.sub(r",\s*arm64e\.x1-\w+(?=[,\s\]])", "", text)  # newer than lld 18 knows
text = re.sub(r"arm64e\.x1-\w+\s*,\s*", "", text)
for name in ("System", "c", "m"):
    open(f"{sys.argv[1]}/lib{name}.tbd", "w").write(text)
PY
fi

export CC_aarch64_apple_darwin=clang CC_x86_64_apple_darwin=clang
export CFLAGS_aarch64_apple_darwin=--target=arm64-apple-macos11
export CFLAGS_x86_64_apple_darwin=--target=x86_64-apple-macos10.13
export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=$ROOT/scripts/mac-ld
export CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER=$ROOT/scripts/mac-ld
export CARGO_PROFILE_RELEASE_STRIP=false

cd "$ROOT/src-tauri"
pids=()
for arch in aarch64 x86_64; do
  CARGO_TARGET_DIR=$CACHE/target-$arch cargo build --release --locked \
    --features tauri/custom-protocol --target $arch-apple-darwin &
  pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid"; done

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
APP=$WORK/Clawd.app/Contents
mkdir -p "$APP/MacOS" "$APP/Resources"
llvm-lipo-18 -create "$CACHE"/target-{aarch64/aarch64,x86_64/x86_64}-apple-darwin/release/clawd -output "$APP/MacOS/clawd"
chmod 755 "$APP/MacOS/clawd"
cp icons/icon.icns "$ROOT/clawd.config.json" "$APP/Resources/"
sed "s/@VERSION@/$VERSION/g" "$ROOT/scripts/Info.plist" > "$APP/Info.plist"
"$SIGN" sign "$WORK/Clawd.app"

mkdir -p "$ROOT/updates"
rm -f "$ROOT"/updates/Clawd-*.zip
ZIP=Clawd-$VERSION.zip
(cd "$WORK" && zip -qry "$ROOT/updates/$ZIP" Clawd.app)
SHA=$(sha256sum "$ROOT/updates/$ZIP" | cut -d' ' -f1)
printf '{ "version": "%s", "file": "%s", "sha256": "%s" }\n' "$VERSION" "$ZIP" "$SHA" > "$ROOT/updates/latest.json"
cat "$ROOT/updates/latest.json"
