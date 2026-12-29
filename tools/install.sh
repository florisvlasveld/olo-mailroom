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
# (All of it is copied before anything is renamed: a disk that is full changes nothing.)
rm -rf "$PREFIX/lib/.mailroom.new" "$PREFIX/lib/.mailroom.old"
cp -R -P "$HERE/lib/mailroom" "$PREFIX/lib/.mailroom.new"
cp "$HERE/bin/mailroom" "$PREFIX/bin/.mailroom.new"
chmod 755 "$PREFIX/bin/.mailroom.new"
# (The engine first: the new program may ask something new of it.)
if [ -e "$PREFIX/lib/mailroom" ]; then mv "$PREFIX/lib/mailroom" "$PREFIX/lib/.mailroom.old"; fi
mv "$PREFIX/lib/.mailroom.new" "$PREFIX/lib/mailroom"
# (The icon before the entry that names it: who doesn't find it remembers that.)
cp "$HERE/share/icons/hicolor/scalable/apps/$ID.svg" "$PREFIX/share/icons/hicolor/scalable/apps/$ID.svg"
# (By its path: Olo's session has only Olo's own folder on PATH.)
# (Renamed too: Olo's programs read their list again when the folder changes, and not when a file in it does.
# The Shelf went on opening a Mailroom that was somewhere else before.)
sed "s|^Exec=mailroom|Exec=$PREFIX/bin/mailroom|" "$HERE/share/applications/$ID.desktop" > "$PREFIX/share/applications/.$ID.desktop.new"
mv -f "$PREFIX/share/applications/.$ID.desktop.new" "$PREFIX/share/applications/$ID.desktop"
# (Last: a service that runs sees it, and starts again as the new one.)
mv -f "$PREFIX/bin/.mailroom.new" "$PREFIX/bin/mailroom"
rm -rf "$PREFIX/lib/.mailroom.old"
echo "Mailroom is installed in $PREFIX ($(cat "$HERE/BUILT-FOR" 2> /dev/null || echo 'Olo release unknown'))."
if [ -n "$OLD" ]; then
    echo "A Mailroom window that is open is still the old version. Quit Mailroom and start it again."
fi

# (Mailroom knows which packages its engine needs: an update asks it too.)
LACKS=$("$PREFIX/bin/mailroom" --lacks 2> /dev/null) || LACKS=
if [ -n "$LACKS" ]; then
    echo
    echo "$LACKS"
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
