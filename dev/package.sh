#!/bin/sh
# The release tarball: the binary beside dist/'s files and install.sh.
#
#   sh dev/package.sh path/to/triton OUTDIR
#
# Writes OUTDIR/triton-<arch>-linux.tar.zst and its .sha256. Unpacked, it
# installs with `sudo sh install.sh` (or `sh install.sh` for one user).
set -eu

binary=${1:?usage: dev/package.sh path/to/triton OUTDIR}
out=${2:?usage: dev/package.sh path/to/triton OUTDIR}
repo=$(cd "$(dirname "$0")/.." && pwd)
arch=$(uname -m)
name="triton-$arch-linux"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name" "$out"
cp -R "$repo/dist/." "$stage/$name/"
install -m755 "$binary" "$stage/$name/triton"
cp "$repo/LICENSE" "$repo/README.md" "$stage/$name/"

# Reproducible: fixed order, owner and time (the commit's).
mtime=$(git -C "$repo" log -1 --format=%ct 2>/dev/null || echo 0)
tar -C "$stage" --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$mtime" -cf - "$name" | zstd -q -19 -T0 -f -o "$out/$name.tar.zst"
(cd "$out" && sha256sum "$name.tar.zst" >"$name.tar.zst.sha256")
echo "$out/$name.tar.zst"
