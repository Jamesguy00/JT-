#!/bin/sh
# Install jtminus without Rust.
#
#   curl -fsSL https://raw.githubusercontent.com/Jamesguy00/JT-/main/install.sh | sh
#
# The script downloads the latest GitHub Release for this machine, checks it
# against SHA256SUMS, and copies jtminus onto PATH. macOS arm64, macOS x86_64,
# Linux x86_64, and Linux arm64 are published. Windows builds are on the
# release page as a tarball containing jtminus.exe. Set JTMINUS_TAG=v0.1.0 to
# pin a release.
# Set JTMINUS_INSTALL_DIR to choose the directory. The default is /usr/local/bin
# when that directory is writable, and ~/.local/bin otherwise.

set -eu

repo="Jamesguy00/JT-"

target_for() {
  os=$1
  machine=$2
  case "$os" in
    Darwin)
      case "$machine" in
        arm64 | aarch64) printf '%s\n' "aarch64-apple-darwin" ;;
        x86_64) printf '%s\n' "x86_64-apple-darwin" ;;
        *) return 1 ;;
      esac
      ;;
    Linux)
      case "$machine" in
        x86_64 | amd64) printf '%s\n' "x86_64-unknown-linux-gnu" ;;
        aarch64 | arm64) printf '%s\n' "aarch64-unknown-linux-gnu" ;;
        *) return 1 ;;
      esac
      ;;
    *) return 1 ;;
  esac
}

install_dir() {
  if [ -n "${JTMINUS_INSTALL_DIR:-}" ]; then
    mkdir -p "$JTMINUS_INSTALL_DIR"
    printf '%s\n' "$JTMINUS_INSTALL_DIR"
    return
  fi
  if [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
    printf '%s\n' "/usr/local/bin"
    return
  fi
  if [ -d /usr/local ] && [ -w /usr/local ]; then
    mkdir -p /usr/local/bin
    if [ -w /usr/local/bin ]; then
      printf '%s\n' "/usr/local/bin"
      return
    fi
  fi
  mkdir -p "${HOME}/.local/bin"
  printf '%s\n' "${HOME}/.local/bin"
}

resolve_tag() {
  if [ -n "${JTMINUS_TAG:-}" ]; then
    tag=$JTMINUS_TAG
    case "$tag" in
      v*) ;;
      *) tag="v${tag}" ;;
    esac
    printf '%s\n' "$tag"
    return
  fi
  url=$(curl -fsSL -o /dev/null -w '%{url_effective}' "https://github.com/${repo}/releases/latest") || url=""
  tag=${url##*/}
  case "$tag" in
    v*)
      printf '%s\n' "$tag"
      ;;
    *)
      echo "No JT- release was found." >&2
      echo "Push a version tag such as v0.1.0, or install from a clone:" >&2
      echo "  cargo install --path crates/jtminus-cli" >&2
      return 1
      ;;
  esac
}

verify_checksum() {
  file=$1
  sums=$2
  name=$(basename "$file")
  expected=$(awk -v name="$name" '
    NF >= 2 {
      file = $2
      sub(/^\*/, "", file)
      if (file == name) {
        print $1
        exit
      }
    }
  ' "$sums")
  if [ -z "$expected" ]; then
    echo "SHA256SUMS has no entry for ${name}." >&2
    return 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$file" | awk '{ print $1 }')
  elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$file" | awk '{ print $1 }')
  else
    echo "Install sha256sum or shasum to verify the download." >&2
    return 1
  fi
  if [ "$actual" != "$expected" ]; then
    echo "Checksum mismatch for ${name}." >&2
    echo "Expected ${expected}." >&2
    echo "Download was ${actual}." >&2
    return 1
  fi
}

print_path_hint() {
  dest=$1
  echo "Installed jtminus to ${dest}/jtminus"
  case ":${PATH}:" in
    *":${dest}:"*)
      echo "jtminus is already on your PATH."
      ;;
    *)
      echo "Add it to your PATH:"
      printf '  export PATH="%s:$PATH"\n' "$dest"
      echo "Add that line to your shell profile to keep it."
      ;;
  esac
  echo "Run a program:"
  echo "  jtminus run hello.jtm"
  echo "Start the REPL:"
  echo "  jtminus"
}

find_binary() {
  root=$1
  if [ -f "${root}/jtminus" ]; then
    printf '%s\n' "${root}/jtminus"
    return
  fi
  for candidate in "${root}"/*/jtminus; do
    if [ -f "$candidate" ]; then
      printf '%s\n' "$candidate"
      return
    fi
  done
  return 1
}

main() {
  os=$(uname -s)
  machine=$(uname -m)
  if ! target=$(target_for "$os" "$machine"); then
    echo "This installer has builds for macOS arm64, macOS x86_64, Linux x86_64, and Linux arm64." >&2
    echo "This machine is ${os} ${machine}." >&2
    echo "Windows builds are tarballs named jtminus-<tag>-x86_64-pc-windows-msvc.tar.gz on the release page." >&2
    exit 1
  fi
  tag=$(resolve_tag)
  archive="jtminus-${tag}-${target}.tar.gz"
  dest=$(install_dir)
  if [ "${JTMINUS_DRY_RUN:-}" = "1" ]; then
    echo "tag=${tag}"
    echo "target=${target}"
    echo "archive=${archive}"
    echo "dest=${dest}"
    exit 0
  fi

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  base=${JTMINUS_BASE_URL:-https://github.com/${repo}/releases/download/${tag}}
  base=${base%/}
  echo "Downloading ${archive}"
  curl -fsSL "${base}/${archive}" -o "${tmp}/${archive}"
  curl -fsSL "${base}/SHA256SUMS" -o "${tmp}/SHA256SUMS"
  verify_checksum "${tmp}/${archive}" "${tmp}/SHA256SUMS"
  mkdir -p "${tmp}/unpack"
  tar -xzf "${tmp}/${archive}" -C "${tmp}/unpack"
  if ! bin=$(find_binary "${tmp}/unpack"); then
    echo "The archive did not contain jtminus." >&2
    exit 1
  fi
  chmod +x "$bin"
  cp "$bin" "${dest}/jtminus"
  chmod +x "${dest}/jtminus"
  print_path_hint "$dest"
}

if [ -z "${JTMINUS_LIB:-}" ]; then
  main "$@"
fi
