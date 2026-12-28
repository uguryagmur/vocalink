VocalInk for Linux (x86_64)

Talk to write, and hear what you wrote. Free software, GPL-3.0-or-later.
https://github.com/uguryagmur/vocalink

INSTALL (only for you; no password needed)
    ./install.sh
Then open VocalInk from your applications menu, or run: ~/.local/bin/vocalink
It opens in your web browser. Your writing is kept in ~/VocalInk.

REMOVE
    ~/.local/share/vocalink/uninstall.sh
Your writing and the downloaded models stay until you delete them yourself.

TRY IT WITHOUT INSTALLING
    ./vocalink
This keeps documents and models in a folder "data" where you run it.

YOU NEED
- A 64-bit Intel or AMD processor from about 2013 or later (AVX2).
- glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36, or newer).
- A web browser.

OPTIONAL
- zenity or kdialog: the usual "open" and "save as" windows.
- espeak-ng: reading aloud (the voice sounds robotic).
- LibreOffice: old Word (.doc), OpenDocument, RTF and HTML files.

The AI models run on the processor. Download them inside the app.
