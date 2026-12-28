VocalInk for Linux (x86_64)

Talk to write, and hear what you wrote. Free software, GPL-3.0-or-later.
https://github.com/uguryagmur/vocalink

INSTALL (only for you; no password needed)
    ./install.sh
Then open VocalInk from your applications menu, or run: ~/.local/bin/vocalink
It opens in its own window when your computer has WebKitGTK 4.1, and in your web
browser when it does not. Your writing is kept in ~/VocalInk.
(There are also .deb and .rpm packages, which fetch what is needed.)

REMOVE
    ~/.local/share/vocalink/uninstall.sh
Your writing and the downloaded models stay until you delete them yourself.

TRY IT WITHOUT INSTALLING
    ./vocalink
This keeps documents and models in a folder "data" where you run it.

YOU NEED
- A 64-bit Intel or AMD processor with AVX2 (most from 2014 on). On an older
  one VocalInk says so and does not start.
- glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36, or newer).
- For its own window: WebKitGTK 4.1 and GStreamer's "good" plugins
  (Ubuntu and Debian: libwebkit2gtk-4.1-0 gstreamer1.0-plugins-good;
  Fedora: webkit2gtk4.1 gstreamer1-plugins-good). Otherwise: a web browser.

OPTIONAL
- zenity or kdialog: the usual "open" and "save as" windows.
- espeak-ng: reading aloud (the voice sounds robotic).
- LibreOffice: old Word (.doc), OpenDocument, RTF and HTML files.

The AI models run on the processor. Download them inside the app.
