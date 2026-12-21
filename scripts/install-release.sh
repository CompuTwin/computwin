#!/bin/sh
# Install a published CompuTwin CLI release using the GitHub CLI (`gh`), which
# must be logged in to an account that can read computwin/computwin.
#
#   scripts/install-release.sh VERSION [PREFIX]
#
# Unpacks into PREFIX/share/computwin/computwin-VERSION-TARGET (PREFIX defaults
# to ~/.local) and writes PREFIX/bin/computwin, which runs that package.
set -eu

version=${1:?usage: install-release.sh VERSION [PREFIX]}
prefix=${2:-$HOME/.local}
repo=${COMPUTWIN_RELEASE_REPO:-computwin/computwin}

case "$(uname -s)/$(uname -m)" in
    Darwin/arm64) target=aarch64-apple-darwin ;;
    Linux/x86_64) target=x86_64-unknown-linux-gnu ;;
    *) echo "no published CompuTwin package for $(uname -s)/$(uname -m)" >&2; exit 1 ;;
esac

name=computwin-$version-$target
package=$prefix/share/computwin/$name
if [ -e "$package" ]; then
    echo "$package already exists; remove it to reinstall" >&2
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
gh release download "v$version" --repo "$repo" --dir "$work" \
    --pattern "$name.tar.gz" --pattern "$name.tar.gz.sha256"
(
    cd "$work"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum -c "$name.tar.gz.sha256"
    else
        shasum -a 256 -c "$name.tar.gz.sha256"
    fi
)

mkdir -p "$prefix/share/computwin" "$prefix/bin"
tar -xzf "$work/$name.tar.gz" -C "$work"
if [ ! -x "$work/$name/bin/computwin" ]; then
    echo "archive does not contain $name/bin/computwin" >&2
    exit 1
fi
mv "$work/$name" "$package"

# The package launcher resolves its own directory, so call it by its real path
# rather than through a symlink.
cat > "$prefix/bin/computwin" <<WRAPPER
#!/bin/sh
exec "$package/bin/computwin" "\$@"
WRAPPER
chmod 755 "$prefix/bin/computwin"
"$prefix/bin/computwin" --version
