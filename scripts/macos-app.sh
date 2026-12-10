#!/bin/sh
# Builds api-man.app, which opens from Finder, the Dock, Launchpad, or
# Spotlight like any Mac app. A bare binary opens in Terminal instead.
#
#   scripts/macos-app.sh              build target/release/api-man.app
#   scripts/macos-app.sh --install    and copy it to /Applications
#   scripts/macos-app.sh --universal  one app for Apple silicon and Intel Macs
#
# Needs only what building api-man already needs: Rust and Apple's command
# line tools.
set -eu

universal=0
install=0
for arg in "$@"; do
	case "$arg" in
	--universal) universal=1 ;;
	--install) install=1 ;;
	-h | --help)
		sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
		exit 0
		;;
	*)
		echo "Unknown option: $arg (see --help)" >&2
		exit 2
		;;
	esac
done

if [ "$(uname -s)" != Darwin ]; then
	echo "This builds a macOS app: run it on a Mac." >&2
	exit 1
fi

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)

if [ "$universal" = 1 ]; then
	rustup target add aarch64-apple-darwin x86_64-apple-darwin
	cargo build --release -p api-man --target aarch64-apple-darwin
	cargo build --release -p api-man --target x86_64-apple-darwin
	out=target/universal/release
	mkdir -p "$out"
	lipo -create -output "$out/api-man" \
		target/aarch64-apple-darwin/release/api-man \
		target/x86_64-apple-darwin/release/api-man
else
	cargo build --release -p api-man
	out=target/release
fi

app="$out/api-man.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$out/api-man" "$app/Contents/MacOS/api-man"

# Every icon size macOS asks for, from the 1024 px original.
work=$(mktemp -d "${TMPDIR:-/tmp}/api-man-icon.XXXXXX")
trap 'rm -rf "$work"' EXIT
iconset="$work/api-man.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
	double=$((size * 2))
	sips -z "$size" "$size" crates/app/assets/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
	sips -z "$double" "$double" crates/app/assets/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/api-man.icns"

cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>api-man</string>
	<key>CFBundleExecutable</key>
	<string>api-man</string>
	<key>CFBundleIconFile</key>
	<string>api-man</string>
	<key>CFBundleIdentifier</key>
	<string>io.github.dvno-v.api-man</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>api-man</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.developer-tools</string>
	<key>LSMinimumSystemVersion</key>
	<string>10.13</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSSupportsAutomaticGraphicsSwitching</key>
	<true/>
</dict>
</plist>
EOF

# An ad-hoc signature: Apple silicon runs nothing unsigned, and the bundle
# needs one of its own once the binary is inside it.
codesign --force --sign - "$app"

if [ "$install" = 1 ]; then
	dest=/Applications
	[ -w "$dest" ] || dest="$HOME/Applications"
	mkdir -p "$dest"
	rm -rf "$dest/api-man.app"
	cp -R "$app" "$dest/"
	echo "Installed $dest/api-man.app. Open it from Launchpad or Spotlight."
else
	echo "Built $app"
	echo "Open it with: open \"$app\", or drag it into Applications."
fi
