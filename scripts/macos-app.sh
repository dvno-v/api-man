#!/bin/sh
# Builds api-man.app, which opens from Finder, the Dock, Launchpad, or
# Spotlight like any Mac app. A bare binary opens in Terminal instead.
#
#   scripts/macos-app.sh              build target/release/api-man.app
#   scripts/macos-app.sh --install    and copy it to /Applications
#   scripts/macos-app.sh --universal  one app for Apple silicon and Intel Macs
#
# Uses Rust, Apple's command line tools, and macOS's built-in Perl.
# Custom Cargo target directories are respected.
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

work=$(mktemp -d "${TMPDIR:-/tmp}/api-man-build.XXXXXX")
stage=
installed=0
cleanup() {
	status=$?
	trap - EXIT
	trap '' HUP INT TERM
	if [ -n "$stage" ]; then
		if [ "$installed" = 0 ] && { [ -e "$stage/previous.app" ] || [ -L "$stage/previous.app" ]; }; then
			if [ -e "$dest/api-man.app" ] || [ -L "$dest/api-man.app" ] ||
				! mv "$stage/previous.app" "$dest/api-man.app"; then
				echo "Could not restore the previous app; it is preserved at $stage/previous.app" >&2
				stage=
			fi
		fi
		[ -z "$stage" ] || rm -rf "$stage"
	fi
	rm -rf "$work"
	exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Read Cargo's executable path rather than assuming a target directory or
# architecture. Keep build failures separate from parsing so they cannot be
# hidden by a successful parser or an executable left from an earlier build.
build_binary() {
	messages="$work/cargo.jsonl"
	cargo build --locked --release -p api-man --bin api-man \
		--message-format=json-render-diagnostics "$@" >"$messages" || return "$?"
	binary=$(perl -MJSON::PP -e '
		binmode STDOUT, ":encoding(UTF-8)";
		my @binaries;
		while (<>) {
			my $message = decode_json($_);
			next unless $message->{reason} eq "compiler-artifact"
				&& $message->{target}{name} eq "api-man"
				&& grep { $_ eq "bin" } @{$message->{target}{kind}};
			push @binaries, $message->{executable} if defined $message->{executable};
		}
		die "Cargo did not report exactly one api-man executable\n" unless @binaries == 1;
		print $binaries[0];
	' "$messages") || return "$?"
	if [ ! -f "$binary" ]; then
		echo "Cargo reported a missing executable: $binary" >&2
		return 1
	fi
	printf '%s\n' "$binary"
}

if [ "$universal" = 1 ]; then
	rustup target add aarch64-apple-darwin x86_64-apple-darwin
	arm_binary=$(build_binary --target aarch64-apple-darwin)
	intel_binary=$(build_binary --target x86_64-apple-darwin)
	arm_dir=$(dirname "$arm_binary")
	target_dir=$(dirname "$(dirname "$arm_dir")")
	out="$target_dir/universal/release"
	mkdir -p "$out"
	binary="$out/api-man"
	lipo -create -output "$binary" "$arm_binary" "$intel_binary"
else
	binary=$(build_binary)
	out=$(dirname "$binary")
fi

app="$out/api-man.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/api-man"

# Every icon size macOS asks for, from the 1024 px original.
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
	# Stage on the destination filesystem so the final moves are renames.
	# The exit trap restores the previous app if activation fails or is interrupted.
	stage=$(mktemp -d "$dest/.api-man-install.XXXXXX")
	cp -R "$app" "$stage/api-man.app"
	codesign --verify --strict "$stage/api-man.app"
	if [ -e "$dest/api-man.app" ] || [ -L "$dest/api-man.app" ]; then
		mv "$dest/api-man.app" "$stage/previous.app"
	fi
	mv "$stage/api-man.app" "$dest/api-man.app"
	installed=1
	echo "Installed $dest/api-man.app. Open it from Launchpad or Spotlight."
else
	echo "Built $app"
	echo "Open it with: open \"$app\", or drag it into Applications."
fi
