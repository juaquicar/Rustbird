#!/bin/bash
# Run offline checks with synthetic data. Public service probes are opt-in.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --check
desktop-file-validate ui/rustbird.desktop
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
scripts/test-desktop.sh
scripts/test-keyring.sh
if [[ "${RUSTBIRD_PUBLIC_PROBES:-}" == 1 ]]; then
    cargo test --locked --lib public_mail_tls -- --ignored --nocapture
    RUSTBIRD_TEST_ISPDB=1 scripts/test-desktop.sh
fi
cargo build --locked --release
target/release/rustbird --version
for version in 0.1.0 0.2.0 0.2.1 0.3.0 0.4.0 0.5.0; do
    package="dist/rustbird_${version}_$(dpkg --print-architecture).deb"
    if [[ -f "$package" ]]; then
        echo "Verificando actualización desde $version"
        scripts/test-upgrade.sh "$package"
    fi
done
