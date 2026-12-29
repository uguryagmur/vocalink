VocalInk for Linux (x86_64)

Talk to write, and hear what you wrote. Free software, GPL-3.0-or-later.
https://github.com/uguryagmur/vocalink

INSTALL (only for you; no password needed)
    ./install.sh
Then open VocalInk from your applications menu, or run: ~/.local/bin/vocalink
It opens in its own window when your computer has WebKitGTK 4.1, and in your web
browser when it does not. Your writing is kept in ~/VocalInk.
(There are also .deb and .rpm packages, which fetch what is needed.)

UPDATE
Install the new version over the old one, the same way. Your writing, models and
settings stay. VocalInk does not look for new versions by itself: that would use
the internet. They are at https://github.com/uguryagmur/vocalink/releases

REMOVE
The folder VocalInk in your home folder is your writing. Keep it, or copy
what you need, before you delete it. Quit VocalInk first, then use the line
that fits how you installed it:
    sudo apt remove vocalink
    sudo dnf remove vocalink
    ~/.local/share/vocalink/uninstall.sh
To remove your data too, delete these folders:
    ~/.local/share/vocalink    downloaded models, window settings
    ~/VocalInk                 your writing and recordings
(.local is hidden: press Ctrl+H in your file manager to see it.)
Files you saved elsewhere stay. The window's cache may be left in
~/.cache/vocalink; it holds none of your writing and may be deleted.

TRY IT WITHOUT INSTALLING
    ./vocalink
This keeps your writing in ~/VocalInk and models in ~/VocalInk/models.

YOU NEED
- A 64-bit Intel or AMD processor with AVX2 (from about 2013 or later). On an
  older one VocalInk says so and does not start.
- glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36, or newer).
- For its own window: WebKitGTK 4.1 and GStreamer's "good" plugins
  (Ubuntu and Debian: libwebkit2gtk-4.1-0 gstreamer1.0-plugins-good;
  Fedora: webkit2gtk4.1 gstreamer1-plugins-good). Otherwise: a web browser.

OPTIONAL
- zenity or kdialog: "open" and "save as" windows when it runs in your browser.
- espeak-ng: reading aloud (the voice sounds robotic).
- LibreOffice: old Word (.doc), OpenDocument, RTF and HTML files.

The AI models run on the processor. Download them inside the app.
