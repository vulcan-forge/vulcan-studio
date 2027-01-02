#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
if [[ $EUID == 0 && -n "${SUDO_USER:-}" && "$SUDO_USER" != root ]]; then
    exec sudo -H -u "$SUDO_USER" -- "$BASH" scripts/setup/setup.sh "$@"
fi
exec cargo run --locked --manifest-path setup/Cargo.toml -- "$@"
