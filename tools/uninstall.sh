#!/bin/sh
# Takes away what install.sh put in PREFIX (~/.local unless given), and the
# login item that checks for new mail. Quit Mailroom first.
#
#   ./uninstall.sh [PREFIX]
#
# Your mail stays with your provider, and your accounts in Olo's Integrations. The copy
# on this computer stays too, in ~/.local/share/mailroom, because it may hold
# drafts and changes that never got there.
set -eu
PREFIX=${1:-$HOME/.local}
case $PREFIX in /*) ;; *) PREFIX=$(pwd)/$PREFIX ;; esac
ID=io.github.florisvlasveld.Mailroom
rm -f "$PREFIX/bin/mailroom" \
    "$PREFIX/share/applications/$ID.desktop" \
    "$PREFIX/share/icons/hicolor/scalable/apps/$ID.svg"
rm -rf "$PREFIX/lib/mailroom"
# (A Mailroom somewhere else keeps its login item.)
ITEM="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/$ID.Service.desktop"
if grep -qF "\"$PREFIX/bin/mailroom\"" "$ITEM" 2> /dev/null; then rm -f "$ITEM"; fi
echo "Mailroom is removed from $PREFIX."
if [ -d "${XDG_DATA_HOME:-$HOME/.local/share}/mailroom" ]; then
    echo "Its copy of your mail is still in ${XDG_DATA_HOME:-$HOME/.local/share}/mailroom. Delete that folder if you no longer need it."
fi
echo "The service that checks for new mail ends by itself."
