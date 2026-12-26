#!/bin/sh
# Installs Mailroom for Olo for this account: its program in PREFIX/bin, the
# engine that draws mail in PREFIX/lib/mailroom, and its desktop entry and
# its icon under PREFIX/share. PREFIX is ~/.local unless given. Run it from
# the unpacked folder:
#
#   ./install.sh [PREFIX]
#
# Each part goes in under a new name first and is then renamed over the old
# one. The service that is running sees that and starts itself again as the
# new one. A window that is open stays the old one until it is closed.
#
# At the end it says what this computer lacks. It installs none of that
# itself.
set -eu
PREFIX=${1:-$HOME/.local}
case $PREFIX in /*) ;; *) PREFIX=$(pwd)/$PREFIX ;; esac
HERE=$(cd "$(dirname "$0")" && pwd)
ID=io.github.florisvlasveld.Mailroom
OLD=; [ -e "$PREFIX/bin/mailroom" ] && OLD=1
mkdir -p "$PREFIX/bin" "$PREFIX/lib" "$PREFIX/share/applications" "$PREFIX/share/icons/hicolor/scalable/apps"
# (The engine first: the new program may ask something new of it.)
rm -rf "$PREFIX/lib/.mailroom.new" "$PREFIX/lib/.mailroom.old"
cp -R -P "$HERE/lib/mailroom" "$PREFIX/lib/.mailroom.new"
if [ -e "$PREFIX/lib/mailroom" ]; then mv "$PREFIX/lib/mailroom" "$PREFIX/lib/.mailroom.old"; fi
mv "$PREFIX/lib/.mailroom.new" "$PREFIX/lib/mailroom"
rm -rf "$PREFIX/lib/.mailroom.old"
cp "$HERE/bin/mailroom" "$PREFIX/bin/.mailroom.new"
chmod 755 "$PREFIX/bin/.mailroom.new"
mv -f "$PREFIX/bin/.mailroom.new" "$PREFIX/bin/mailroom"
# (The icon before the entry that names it: who doesn't find it remembers that.)
cp "$HERE/share/icons/hicolor/scalable/apps/$ID.svg" "$PREFIX/share/icons/hicolor/scalable/apps/$ID.svg"
# (By its path: Olo's session has only Olo's own folder on PATH.)
sed "s|^Exec=mailroom|Exec=$PREFIX/bin/mailroom|" "$HERE/share/applications/$ID.desktop" > "$PREFIX/share/applications/$ID.desktop"
echo "Mailroom is installed in $PREFIX ($(cat "$HERE/BUILT-FOR" 2> /dev/null || echo 'Olo release unknown'))."
if [ -n "$OLD" ]; then
    echo "A Mailroom window that is open is still the old version. Quit Mailroom and start it again."
fi

# What the engine takes from the system: its package in Fedora, and in Arch.
ENGINE=$PREFIX/lib/mailroom
FEDORA= ARCH= LACKS=
lacks() { # what, Fedora's package, Arch's
    LACKS="$LACKS $1" FEDORA="$FEDORA $2" ARCH="$ARCH $3"
}
command -v bwrap > /dev/null || lacks bwrap bubblewrap bubblewrap
command -v xdg-dbus-proxy > /dev/null || lacks xdg-dbus-proxy xdg-dbus-proxy xdg-dbus-proxy
for lib in $(LD_LIBRARY_PATH="$ENGINE/lib" ldd "$ENGINE/lib/libWPEWebKit-2.0.so.1" "$ENGINE/libexec/mailroom-page" 2> /dev/null | sed -n 's/^[[:space:]]*\([^ ]*\) => not found.*/\1/p' | sort -u); do
    case $lib in
        libatk* | libatspi*) lacks "$lib" at-spi2-atk at-spi2-core ;;
        libatomic*) lacks "$lib" libatomic libatomic ;;
        libavif*) lacks "$lib" libavif libavif ;;
        libepoxy*) lacks "$lib" libepoxy libepoxy ;;
        libgcrypt*) lacks "$lib" libgcrypt libgcrypt ;;
        libharfbuzz*) lacks "$lib" harfbuzz harfbuzz ;;
        libhyphen*) lacks "$lib" hyphen hyphen ;;
        liblcms2*) lacks "$lib" lcms2 lcms2 ;;
        libseccomp*) lacks "$lib" libseccomp libseccomp ;;
        libsoup*) lacks "$lib" libsoup3 libsoup3 ;;
        libsqlite3*) lacks "$lib" sqlite-libs sqlite ;;
        libtasn1*) lacks "$lib" libtasn1 libtasn1 ;;
        libwebp* | libsharpyuv*) lacks "$lib" libwebp libwebp ;;
        # (dnf finds a package by a library in it. pacman doesn't.)
        *) lacks "$lib" "'$lib()(64bit)'" "" ;;
    esac
done
once() { printf '%s\n' "$@" | sort -u | tr '\n' ' ' | sed 's/ $//'; }
if [ -n "$LACKS" ]; then
    echo
    echo "To show mail as it was made, Mailroom needs something that isn't on this computer:$LACKS"
    # (Split on purpose: each word is a package.)
    # shellcheck disable=SC2086
    if ! command -v pacman > /dev/null; then echo "Install it with: sudo dnf install $(once $FEDORA)"
    elif [ -n "$(once $ARCH)" ]; then echo "Install it with: sudo pacman -S --needed $(once $ARCH)"; fi
elif ! bwrap --unshare-user --unshare-net --ro-bind / / true 2> /dev/null; then
    echo
    echo "This computer doesn't let a program make a room of its own (user namespaces are off)."
    echo "Mailroom reads mail only in such a room, so it shows mail as plain words here."
elif ! WHY=$("$PREFIX/bin/mailroom" --engine 2>&1 > /dev/null); then
    echo
    echo "Mailroom can't show mail as it was made on this computer:"
    echo "$WHY" | sed 's/^mailroom: //'
fi
echo
echo "Start it from Deskbar's Olo menu, under Other Applications, or run mailroom in Terminal."
