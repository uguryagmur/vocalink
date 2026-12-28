# Packs what linux/package.sh has put together. The libraries it needs
# (WebKitGTK among them) are found from the programs, so the names hold on every
# rpm system.
Name: vocalink
Version: %{version}
Release: 1
Summary: Talk to write, and hear what you wrote
License: GPL-3.0-or-later
URL: https://github.com/uguryagmur/vocalink
# Recording and playing in the window. Fedora's names, then openSUSE's.
Recommends: (gstreamer1-plugins-good or gstreamer-plugins-good)
Recommends: espeak-ng
Recommends: xdg-utils

%global __strip /bin/true
%global debug_package %{nil}
%global _build_id_links none

%description
A free writing app that works without the internet: what you say is turned into
text on your own computer, and the computer reads it back to you.

%install
cp -a %{root}/. %{buildroot}/

%files
/usr/bin/vocalink
/usr/lib/vocalink
/usr/share/applications/vocalink.desktop
/usr/share/icons/hicolor/scalable/apps/vocalink.svg
/usr/share/doc/vocalink
