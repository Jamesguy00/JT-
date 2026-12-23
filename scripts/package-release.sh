#!/bin/sh
# Pack one jtminus binary into the release tarball layout.
# Usage: scripts/package-release.sh <tag> <target> <binary> <outdir>
# The archive is <outdir>/jtminus-<tag>-<target>.tar.gz and contains ./jtminus.
set -eu

if [ "$#" -ne 4 ]; then
  echo "usage: scripts/package-release.sh <tag> <target> <binary> <outdir>" >&2
  exit 1
fi

tag=$1
target=$2
binary=$3
outdir=$4

case "$tag" in
  v*) ;;
  *)
    echo "tag must look like v0.1.0" >&2
    exit 1
    ;;
esac

if [ ! -f "$binary" ]; then
  echo "binary not found: $binary" >&2
  exit 1
fi

name="jtminus-${tag}-${target}.tar.gz"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
case "$binary" in
  *.exe) packed=jtminus.exe ;;
  *) packed=jtminus ;;
esac
cp "$binary" "$stage/$packed"
chmod +x "$stage/$packed" || true
mkdir -p "$outdir"
tar -C "$stage" -czf "${outdir}/${name}" "$packed"
echo "${outdir}/${name}"
