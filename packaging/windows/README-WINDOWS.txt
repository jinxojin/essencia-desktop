Essencia Desktop for Windows (x86_64)
=====================================

Running Essencia
----------------
1. Extract this entire archive to a folder of your choice (for example,
   %LOCALAPPDATA%\Programs\Essencia).
2. Double-click essencia.exe to launch the app.
3. Essencia stores your local database, media, and settings in:
   %LOCALAPPDATA%\essencia

Windows SmartScreen
-------------------
This release build is not signed with a commercial EV code-signing
certificate. Windows SmartScreen may show "Windows protected your PC"
on first launch. To proceed after verifying the download checksum:
  1. Click "More info".
  2. Click "Run anyway".
You can verify the archive against SHA256SUMS on the GitHub Release page
using PowerShell:
  Get-FileHash .\essencia-<version>-windows-x86_64.zip -Algorithm SHA256

Global Hotkeys
--------------
Default global shortcuts are registered natively on Windows:
  - Super+Alt+E  Capture
  - Super+Alt+R  Voice
  - Super+Alt+K  Search
You can rebind or disable them live in Settings -> Hotkeys.

Local AI Downloads
------------------
Local AI model weights are not bundled in this zip to keep the download
small. Open Settings -> Local AI to download models on demand into
%LOCALAPPDATA%\essencia\models.

Platform Notes
--------------
- Secrets and peer-sync keys are stored in Windows Credential Manager.
- Due-task reminders and pair requests show an in-app toast and dispatch a
  best-effort Windows toast notification.
- Screenshots capture the virtual desktop and single-instance triggers
  (`essencia.exe --trigger search`) communicate over a local named pipe.

License
-------
Essencia is free software licensed under GPL-3.0-or-later. See LICENSE
and THIRD_PARTY_NOTICES.md in this folder.
