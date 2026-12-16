#!/usr/bin/env bash
# Run once, by the owner of the repository, on their own machine:
#
#   ./scripts/release-key.sh
#
# It makes the ed25519 key releases are signed with, puts the private half in
# the repository's secret ACPALIUS_SIGNING_KEY and the public half into
# install-server.sh. Commit that change; the next tag is then a signed release.
# Keep the private key somewhere safe and offline.
set -euo pipefail

die() { echo "error: $*" >&2; exit 1; }
cd "$(dirname "$0")/.."
command -v gh >/dev/null || die "the GitHub CLI (gh) is needed"
command -v openssl >/dev/null || die "openssl is needed"

dir="$HOME/.acpalius"
key="$dir/release-signing.key"
umask 077
mkdir -p "$dir"
if [ -f "$key" ]; then
  echo "using the key in $key"
else
  openssl genpkey -algorithm ed25519 -out "$key"
  echo "new private key: $key"
fi
gh secret set ACPALIUS_SIGNING_KEY <"$key"

public="$(openssl pkey -in "$key" -pubout)"
awk -v key="$public" '
  /^RELEASE_KEY=/ { print "RELEASE_KEY=\047" key "\047"; skip = ($0 !~ /\047.*\047$/); next }
  skip { if ($0 ~ /\047$/) skip = 0; next }
  { print }
' install-server.sh >install-server.sh.new
cat install-server.sh.new >install-server.sh
rm install-server.sh.new
echo "done: commit install-server.sh and push it"
