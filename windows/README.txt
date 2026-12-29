VocalInk for Windows 10 and 11 (64-bit)

Talk to write, and hear what you wrote. Free software, GPL-3.0-or-later.
https://github.com/uguryagmur/vocalink

"WINDOWS PROTECTED YOUR PC"
Windows may show a blue window with these words when you start the installer
or the program. It says this about every program whose maker has not paid for
a certificate; VocalInk is free and has none. It does not mean that something
was found. To go on: click "More info", then "Run anyway". Only do this with a
file you downloaded from the page above.
On Windows 11 with Smart App Control on, Windows may block VocalInk and offer
no "Run anyway". VocalInk cannot run there then.

INSTALL
Run VocalInk-windows-x64-setup.exe. No administrator password is needed. Then
open VocalInk from the Start menu.
Or use the zip file: unpack it anywhere and double-click vocalink.exe.

YOUR WRITING
It is kept in the folder VocalInk in your user folder. Downloaded speech models
are in %LOCALAPPDATA%\VocalInk\models.

UPDATE
Run the new installer over the old version, or unpack the new zip file in place
of the old folder. Your writing, models and settings stay. VocalInk does not look
for new versions by itself: that would use the internet. They are at
https://github.com/uguryagmur/vocalink/releases

REMOVE
The folder VocalInk in your user folder is your writing. Keep it, or copy
what you need, before you delete it. Quit VocalInk first.
Installed: Settings, Apps, then "Installed apps" (Windows 11) or "Apps &
features" (Windows 10), VocalInk, Uninstall.
Zip file: delete the folder you unpacked.
To remove your data too, delete these folders:
    %LOCALAPPDATA%\VocalInk   downloaded models, window settings, log
    VocalInk                  in your user folder: your writing and recordings
(Type %LOCALAPPDATA% into the address bar of File Explorer to get there.)
Files you saved elsewhere stay. Windows also keeps a small empty folder for the
AI helpers, %LOCALAPPDATA%\Packages\VocalInk.helpers; you may delete it.

GOOD TO KNOW
- If you refused the microphone: Windows Settings, Privacy (& security),
  Microphone, and allow desktop apps to use it.
- You need a 64-bit Intel or AMD processor with AVX2 (from about 2013 or
  later). On an older one VocalInk says so and does not start.
- VocalInk needs Windows' own Edge WebView2, which Windows 10 and 11 normally
  have. Without it VocalInk opens in your web browser.
- The parts that understand speech run without any access to the internet.
  Windows enforces this. Should it ever fail to, they do not start and
  VocalInk says so.
- Reading aloud uses the voices of Windows. More voices: Settings, Time &
  language, Speech.
- Old Word (.doc), OpenDocument, RTF and web page files cannot be opened on
  Windows yet: save them as Word (.docx) first.
- Dictation uses the processor, not the graphics chip.
- If something goes wrong, %LOCALAPPDATA%\VocalInk\VocalInk.log says what.
