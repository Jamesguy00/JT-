#!/bin/sh
# Write release checksums into Formula/jtminus.rb.
# Usage: scripts/fill-checksums.sh SHA256SUMS [version] [formula]
# version is 0.1.0 or v0.1.0. When omitted, the formula's version line stays.
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 3 ]; then
  echo "usage: scripts/fill-checksums.sh SHA256SUMS [version] [formula]" >&2
  exit 1
fi

sums=$1
version=${2:-}
formula=${3:-Formula/jtminus.rb}

case "$version" in
  v*) version=${version#v} ;;
esac

if [ ! -f "$sums" ]; then
  echo "checksum file not found: $sums" >&2
  exit 1
fi
if [ ! -f "$formula" ]; then
  echo "formula not found: $formula" >&2
  exit 1
fi

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT

awk -v sums="$sums" -v version="$version" '
BEGIN {
  while ((getline line < sums) > 0) {
    if (line ~ /^#/ || line ~ /^[[:space:]]*$/) {
      continue
    }
    split(line, parts, /[[:space:]]+/)
    hash = parts[1]
    name = parts[2]
    sub(/^\*/, "", name)
    if (name ~ /aarch64-unknown-linux-gnu/) {
      hashes["aarch64-unknown-linux-gnu"] = hash
    } else if (name ~ /aarch64-apple-darwin/) {
      hashes["aarch64-apple-darwin"] = hash
    } else if (name ~ /x86_64-unknown-linux-gnu/) {
      hashes["x86_64-unknown-linux-gnu"] = hash
    } else if (name ~ /x86_64-apple-darwin/) {
      hashes["x86_64-apple-darwin"] = hash
    }
  }
  close(sums)
  missing = 0
  for (target in hashes) {
    seen[target] = 0
  }
}
function fail(message) {
  print message > "/dev/stderr"
  exit 1
}
/^[[:space:]]*version "/ && version != "" {
  print "  version \"" version "\""
  next
}
pending != "" && $0 ~ /sha256 "/ {
  if (!(pending in hashes) || hashes[pending] == "") {
    fail("SHA256SUMS has no entry for " pending)
  }
  match($0, /^[[:space:]]*/)
  indent = substr($0, RSTART, RLENGTH)
  print indent "sha256 \"" hashes[pending] "\""
  seen[pending] = 1
  pending = ""
  next
}
{
  print
  if ($0 ~ /aarch64-unknown-linux-gnu/) {
    pending = "aarch64-unknown-linux-gnu"
  } else if ($0 ~ /aarch64-apple-darwin/) {
    pending = "aarch64-apple-darwin"
  } else if ($0 ~ /x86_64-unknown-linux-gnu/) {
    pending = "x86_64-unknown-linux-gnu"
  } else if ($0 ~ /x86_64-apple-darwin/) {
    pending = "x86_64-apple-darwin"
  }
}
END {
  if (pending != "") {
    fail("formula is missing a sha256 line after " pending)
  }
  n = 0
  for (target in hashes) {
    n++
    if (seen[target] != 1) {
      fail("formula has no URL for " target)
    }
  }
  if (n < 4) {
    fail("SHA256SUMS needs the macOS arm64, macOS x86_64, Linux x86_64, and Linux arm64 archives")
  }
}
' "$formula" > "$tmp"

mv "$tmp" "$formula"
trap - EXIT
echo "updated $formula"
