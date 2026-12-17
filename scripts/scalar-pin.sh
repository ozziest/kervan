#!/usr/bin/env bash
# Pins a Scalar API Reference version for `kervan::docs_ui`:
#   scripts/scalar-pin.sh 1.86.1
# Downloads the bundle from the npm registry and from jsDelivr, checks that the bytes are the
# same, and prints the constants to copy into crates/kervan/src/docs_ui.rs.
set -euo pipefail

version="${1:?usage: scripts/scalar-pin.sh <version>}"
file="dist/browser/standalone.js"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

tarball="$(curl -sSf "https://registry.npmjs.org/@scalar/api-reference/$version" \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["dist"]["tarball"])')"
curl -sSfL "$tarball" | tar -xz -C "$work" "package/$file"
url="https://cdn.jsdelivr.net/npm/@scalar/api-reference@$version/$file"
curl -sSfL -o "$work/cdn.js" "$url"

if ! cmp -s "$work/package/$file" "$work/cdn.js"; then
  echo "the CDN file differs from the npm package: do not pin it" >&2
  exit 1
fi

sri="sha384-$(openssl dgst -sha384 -binary "$work/cdn.js" | openssl base64 -A)"
echo "pub const SCALAR_VERSION: &str = \"$version\";"
echo "const SCALAR_URL: &str = \"$url\";"
echo "const SCALAR_SRI: &str = \"$sri\";"
