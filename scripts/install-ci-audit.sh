#!/bin/sh
# cargo-audit 0.23.0 ships a lockfile with yanked Serde and pin-project-lite
# versions. Update only the affected tool dependencies, outside the app tree.
set -eu
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
curl --fail --silent --show-error --retry 3 --proto '=https' \
    https://static.crates.io/crates/cargo-audit/cargo-audit-0.23.0.crate -o audit.crate
echo '956f85aedfb64db887ec38466f982fc2b1ae55de726d4a12f2fddd5b812c6446  audit.crate' | sha256sum --check
tar -xzf audit.crate
cd cargo-audit-0.23.0
cargo update -p serde --precise 1.0.230
cargo update -p pin-project-lite --precise 0.2.19
cargo update -p serde_json --precise 1.0.157
cargo update -p quinn-proto --precise 0.11.19
cargo update -p quinn-udp --precise 0.5.16
cargo update -p rustix@1.1.5 --precise 1.1.6
cargo update -p form_urlencoded --precise 1.2.3
cargo update -p url --precise 2.5.9
echo '7bcbebff990bb706903548f9425068648f21b96d8a6435c5c844334f3814886b  Cargo.lock' | sha256sum --check
cargo install --locked --no-default-features --path .
