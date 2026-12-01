#!/usr/bin/env bash
# Build from this source checkout and install the result for the development
# instance user (ai-manager-dev, or $ATREON_DEV_USER). Never touches the
# production user.
#
# Usage: scripts/deploy-dev.sh
# Then restart the development server (see docs/INSTALLATION_AND_DEPLOYMENT.md).
set -euo pipefail

DEV_USER=${ATREON_DEV_USER:-ai-manager-dev}
DEV_HOME=/home/$DEV_USER
REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

if [ "$(id -u)" -eq 0 ]; then
    echo "Run this as your normal user; it uses sudo only for the install steps." >&2
    exit 1
fi
if ! id "$DEV_USER" >/dev/null 2>&1; then
    echo "User $DEV_USER does not exist; create it first." >&2
    exit 1
fi

cd "$REPO_ROOT"
echo "==> Building the server (release)"
cargo build --release -p atreon
echo "==> Building the web UI"
pnpm install --frozen-lockfile
pnpm web:build

echo "==> Installing for $DEV_USER (sudo)"
sudo install -d -o "$DEV_USER" -g "$DEV_USER" -m 0700 \
    "$DEV_HOME/.local" "$DEV_HOME/.local/bin" "$DEV_HOME/.local/share"
sudo install -o "$DEV_USER" -g "$DEV_USER" -m 0755 \
    target/release/atreon "$DEV_HOME/.local/bin/atreon"
sudo rm -rf "$DEV_HOME/.local/share/atreon-web"
sudo cp -r apps/web/dist "$DEV_HOME/.local/share/atreon-web"
sudo chown -R "$DEV_USER:$DEV_USER" "$DEV_HOME/.local/share/atreon-web"

echo "==> Installed $(sudo -u "$DEV_USER" "$DEV_HOME/.local/bin/atreon" --version)"
echo "Restart the development server to use the new build."
