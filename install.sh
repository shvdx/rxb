#!/bin/sh
set -eu

repo=shvdx/rxb
dir=${RXB_INSTALL_DIR:-$HOME/.local/bin}

case "$(uname -s)" in
    Darwin) os=apple-darwin ;;
    Linux) os=unknown-linux-musl ;;
    *) echo "rxb: no build for $(uname -s)" >&2; exit 1 ;;
esac

case "$(uname -m)" in
    arm64 | aarch64) arch=aarch64 ;;
    x86_64 | amd64) arch=x86_64 ;;
    *) echo "rxb: no build for $(uname -m)" >&2; exit 1 ;;
esac

if [ -n "${RXB_VERSION:-}" ]; then
    base=https://github.com/$repo/releases/download/$RXB_VERSION
else
    base=https://github.com/$repo/releases/latest/download
fi

if command -v sha256sum >/dev/null 2>&1; then
    sum="sha256sum"
else
    sum="shasum -a 256"
fi

name=rxb-$arch-$os.tar.gz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -fsSL "$base/$name" -o "$tmp/$name"
curl -fsSL "$base/$name.sha256" -o "$tmp/$name.sha256"
(cd "$tmp" && $sum -c "$name.sha256" >/dev/null)

tar -xzf "$tmp/$name" -C "$tmp"
mkdir -p "$dir"
cp "$tmp/rxb" "$dir/.rxb.new"
mv "$dir/.rxb.new" "$dir/rxb"

echo "installed $("$dir/rxb" --version) to $dir"

case ":$PATH:" in
    *":$dir:"*) ;;
    *) echo "add $dir to your PATH" ;;
esac
