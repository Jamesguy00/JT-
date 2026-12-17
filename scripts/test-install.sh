#!/bin/sh
# Exercise install.sh, the release tarball layout, and the Homebrew checksum rewrite.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$root"

sh -n install.sh
sh -n scripts/package-release.sh
sh -n scripts/fill-checksums.sh

JTMINUS_LIB=1
# shellcheck disable=SC1091
. ./install.sh

[ "$(target_for Darwin arm64)" = "aarch64-apple-darwin" ]
[ "$(target_for Darwin aarch64)" = "aarch64-apple-darwin" ]
[ "$(target_for Darwin x86_64)" = "x86_64-apple-darwin" ]
[ "$(target_for Linux x86_64)" = "x86_64-unknown-linux-gnu" ]
[ "$(target_for Linux amd64)" = "x86_64-unknown-linux-gnu" ]
[ "$(target_for Linux aarch64)" = "aarch64-unknown-linux-gnu" ]
[ "$(target_for Linux arm64)" = "aarch64-unknown-linux-gnu" ]
if target_for Windows x86_64 >/dev/null 2>&1; then
  echo "Windows should not have a published target" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

dry=$(JTMINUS_TAG=v0.1.0 JTMINUS_DRY_RUN=1 JTMINUS_INSTALL_DIR="${work}/dry" sh install.sh)
printf '%s\n' "$dry" | grep -q '^tag=v0.1.0$'
printf '%s\n' "$dry" | grep -q '^target=x86_64-unknown-linux-gnu$'
printf '%s\n' "$dry" | grep -q '^archive=jtminus-v0.1.0-x86_64-unknown-linux-gnu.tar.gz$'
printf '%s\n' "$dry" | grep -q "^dest=${work}/dry$"

stub_bin="${work}/stub-jtminus"
cat > "$stub_bin" <<'EOF'
#!/bin/sh
echo stub-ok
EOF
chmod +x "$stub_bin"

release="${work}/release"
sh scripts/package-release.sh v0.1.0 x86_64-unknown-linux-gnu "$stub_bin" "$release"
sh scripts/package-release.sh v0.1.0 aarch64-apple-darwin "$stub_bin" "$release"
sh scripts/package-release.sh v0.1.0 x86_64-apple-darwin "$stub_bin" "$release"
sh scripts/package-release.sh v0.1.0 aarch64-unknown-linux-gnu "$stub_bin" "$release"
(
  cd "$release"
  sha256sum jtminus-*.tar.gz | sort > SHA256SUMS
)

# The tarball root is the binary, which is what Homebrew's bin.install expects.
listing=$(tar -tzf "${release}/jtminus-v0.1.0-x86_64-unknown-linux-gnu.tar.gz")
[ "$listing" = "jtminus" ]

port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$release" >/tmp/jtminus-install-test-http.log 2>&1 &
server=$!
cleanup() {
  kill "$server" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

i=0
while ! curl -fsS "http://127.0.0.1:${port}/SHA256SUMS" >/dev/null 2>&1; do
  i=$((i + 1))
  if [ "$i" -gt 50 ]; then
    echo "local release server did not start" >&2
    exit 1
  fi
  sleep 0.1
done

dest="${work}/bin"
out=$(
  JTMINUS_TAG=v0.1.0 \
    JTMINUS_BASE_URL="http://127.0.0.1:${port}" \
    JTMINUS_INSTALL_DIR="$dest" \
    sh install.sh
)
[ -x "${dest}/jtminus" ]
[ "$("${dest}/jtminus")" = "stub-ok" ]
printf '%s\n' "$out" | grep -q "Installed jtminus to ${dest}/jtminus"
printf '%s\n' "$out" | grep -q 'export PATH='
printf '%s\n' "$out" | grep -q 'jtminus run hello.jtm'
printf '%s\n' "$out" | grep -q '^  jtminus$'

bad="${work}/bad"
mkdir -p "$bad"
cp "${release}/SHA256SUMS" "$bad/SHA256SUMS"
cp "${release}/jtminus-v0.1.0-x86_64-unknown-linux-gnu.tar.gz" "$bad/jtminus-v0.1.0-x86_64-unknown-linux-gnu.tar.gz"
printf 'x' >> "$bad/jtminus-v0.1.0-x86_64-unknown-linux-gnu.tar.gz"
kill "$server" >/dev/null 2>&1 || true
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$bad" >/tmp/jtminus-install-test-http.log 2>&1 &
server=$!
i=0
while ! curl -fsS "http://127.0.0.1:${port}/SHA256SUMS" >/dev/null 2>&1; do
  i=$((i + 1))
  if [ "$i" -gt 50 ]; then
    echo "bad-checksum server did not start" >&2
    exit 1
  fi
  sleep 0.1
done
if JTMINUS_TAG=v0.1.0 JTMINUS_BASE_URL="http://127.0.0.1:${port}" JTMINUS_INSTALL_DIR="${work}/should-not" sh install.sh >"${work}/bad.out" 2>"${work}/bad.err"; then
  echo "a bad checksum was accepted" >&2
  exit 1
fi
grep -q "Checksum mismatch" "${work}/bad.err"
if [ -e "${work}/should-not/jtminus" ]; then
  echo "a failed install still copied jtminus" >&2
  exit 1
fi

formula="${work}/jtminus.rb"
cp Formula/jtminus.rb "$formula"
sh scripts/fill-checksums.sh "${release}/SHA256SUMS" v0.4.0 "$formula"
grep -q 'version "0.4.0"' "$formula"
arm=$(awk '$2 ~ /aarch64-apple-darwin/ { print $1; exit }' "${release}/SHA256SUMS")
intel=$(awk '$2 ~ /x86_64-apple-darwin/ && $2 !~ /unknown-linux/ { print $1; exit }' "${release}/SHA256SUMS")
linux=$(awk '$2 ~ /x86_64-unknown-linux-gnu/ { print $1; exit }' "${release}/SHA256SUMS")
linux_arm=$(awk '$2 ~ /aarch64-unknown-linux-gnu/ { print $1; exit }' "${release}/SHA256SUMS")
grep -q "sha256 \"${arm}\"" "$formula"
grep -q "sha256 \"${intel}\"" "$formula"
grep -q "sha256 \"${linux}\"" "$formula"
grep -q "sha256 \"${linux_arm}\"" "$formula"
if grep -q '0000000000000000000000000000000000000000000000000000000000000000' "$formula"; then
  echo "placeholder checksums were left in the formula" >&2
  exit 1
fi

if command -v ruby >/dev/null 2>&1; then
  ruby -c Formula/jtminus.rb >/dev/null
  ruby -c "$formula" >/dev/null
fi

if [ -x target/debug/jtminus ]; then
  real="${work}/real"
  sh scripts/package-release.sh v0.1.0 x86_64-unknown-linux-gnu target/debug/jtminus "$real"
  (
    cd "$real"
    sha256sum jtminus-*.tar.gz > SHA256SUMS
  )
  kill "$server" >/dev/null 2>&1 || true
  python3 -m http.server "$port" --bind 127.0.0.1 --directory "$real" >/tmp/jtminus-install-test-http.log 2>&1 &
  server=$!
  i=0
  while ! curl -fsS "http://127.0.0.1:${port}/SHA256SUMS" >/dev/null 2>&1; do
    i=$((i + 1))
    if [ "$i" -gt 50 ]; then
      echo "real-binary server did not start" >&2
      exit 1
    fi
    sleep 0.1
  done
  real_dest="${work}/real-bin"
  JTMINUS_TAG=v0.1.0 \
    JTMINUS_BASE_URL="http://127.0.0.1:${port}" \
    JTMINUS_INSTALL_DIR="$real_dest" \
    sh install.sh >/dev/null
  printf 'print("hello");\n' > "${work}/hello.jtm"
  [ "$("${real_dest}/jtminus" run "${work}/hello.jtm")" = "hello" ]
fi

echo "install tests passed"
