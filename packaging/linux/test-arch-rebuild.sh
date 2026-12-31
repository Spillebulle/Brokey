#!/bin/sh
# A system update that a package from the AUR blocks, with a real pacman.
#
# Makes a small repository in which a library moves from one soname to the
# next, and a package built against the first, and then runs the test
# `live_container_*` of crates/brokey-core/tests/rebuild.rs as an ordinary
# user: Brokey's planner and runner, the real brokey-helper as root.
#
# It installs packages and edits /etc/pacman.conf, so it only runs in a
# throwaway Arch container, as root, and wants to be told so:
#
#   BROKEY_THROWAWAY=yes sh packaging/linux/test-arch-rebuild.sh \
#       <the built `rebuild` test> <the built brokey-helper>
set -eu

test "${BROKEY_THROWAWAY:-}" = yes || {
    echo "This changes the system it runs on. Set BROKEY_THROWAWAY=yes in a throwaway container." >&2
    exit 2
}
test "$(id -u)" = 0 || { echo "Run it as root." >&2; exit 2; }
test_binary=$(realpath "$1")
helper=$(realpath "$2")

pacman -S --noconfirm --needed base-devel git python sudo pacman-contrib >/dev/null
id brokeytest >/dev/null 2>&1 || useradd -m brokeytest
echo 'brokeytest ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/brokeytest

top=/srv/brokey-rebuild
rm -rf "$top"
mkdir -p "$top/repo" "$top/aur"
cp "$test_binary" "$top/rebuild-test"
cp "$helper" "$top/brokey-helper"
chmod 755 "$top/rebuild-test" "$top/brokey-helper"

# publish.sh N: libdemo N, with soname libdemo.so.N, into the repository.
cat > "$top/publish.sh" <<'SH'
#!/bin/sh
set -eu
n=$1
dir=$(mktemp -d)
cd "$dir"
cat > PKGBUILD <<PKG
pkgname=libdemo
pkgver=$n
pkgrel=1
arch=(x86_64)
provides=(libdemo.so)
options=(!debug !strip)
build() {
    echo 'int demo(void) { return $n; }' > demo.c
    gcc -shared -fPIC -Wl,-soname,libdemo.so.$n -o libdemo.so.$n demo.c
}
package() {
    install -Dm755 libdemo.so.$n "\$pkgdir/usr/lib/libdemo.so.$n"
    ln -s libdemo.so.$n "\$pkgdir/usr/lib/libdemo.so"
    echo 'int demo(void);' | install -Dm644 /dev/stdin "\$pkgdir/usr/include/demo.h"
}
PKG
PKGDEST=/srv/brokey-rebuild/repo makepkg -f --noconfirm >/dev/null 2>&1
repo-add -q /srv/brokey-rebuild/repo/brokeytest.db.tar.gz \
    "/srv/brokey-rebuild/repo/libdemo-$n-1-x86_64.pkg.tar.zst" >/dev/null 2>&1
rm -rf "$dir"
SH

# recipe.sh good|bad: demo-tool as the AUR has it, a split package of which
# only the tool is ever installed here.
# recipe.sh plain: demo-plain, which names the library's package and not the
# library, so pacman does not know what it is built against.
cat > "$top/recipe.sh" <<'SH'
#!/bin/sh
set -eu
case $1 in
    good) base=demo-tool names='demo-tool demo-tool-extra' needs=libdemo.so step=true ;;
    bad) base=demo-tool names='demo-tool demo-tool-extra' needs=libdemo.so step=false ;;
    plain) base=demo-plain names=demo-plain needs=libdemo step=true ;;
esac
repo=/srv/brokey-rebuild/aur/$base.git
if [ ! -d "$repo" ]; then git init -q -b master "$repo"; fi
cd "$repo"
git config user.name test
git config user.email test@example.invalid
cat > PKGBUILD <<PKG
pkgbase=$base
pkgname=($names)
pkgver=1
pkgrel=1
arch=(x86_64)
makedepends=(libdemo)
options=(!debug)
build() {
    $step
    printf '#include <demo.h>\n#include <stdio.h>\nint main(void) { printf("%%d\\\\n", demo()); }\n' > tool.c
    gcc -o tool tool.c -ldemo
}
package_$base() {
    depends=($needs)
    install -Dm755 tool "\$pkgdir/usr/bin/$base"
}
package_demo-tool-extra() {
    install -Dm755 tool "\$pkgdir/usr/bin/demo-tool-extra"
}
PKG
git add PKGBUILD
git commit -q --allow-empty -m "$1"
SH
chmod 755 "$top/publish.sh" "$top/recipe.sh"
chown -R brokeytest "$top"

as_user() { sudo -u brokeytest -H env -u XDG_CACHE_HOME "$@"; }
as_user git config --global url."file://$top/aur/".insteadOf https://aur.archlinux.org/
as_user rm -rf /home/brokeytest/.cache/brokey

as_user "$top/publish.sh" 1
python3 -m http.server 8399 --bind 127.0.0.1 --directory "$top/repo" >/dev/null 2>&1 &
server=$!
trap 'kill $server' EXIT
sed -i '/^\[brokeytest\]/,$d' /etc/pacman.conf
printf '[brokeytest]\nSigLevel = Optional TrustAll\nServer = http://127.0.0.1:8399\n' >> /etc/pacman.conf
sleep 1
pacman -Syu --noconfirm libdemo >/dev/null
as_user "$top/recipe.sh" good
as_user "$top/recipe.sh" plain

as_user env BROKEY_E2E="$top" "$top/rebuild-test" --ignored --nocapture --test-threads=1 live_container_
