# runtime/

NovaDroid downloads Google's Android Emulator engine and platform tools (adb) into this folder the first time you run it:

```
runtime/emulator/         the Android Emulator engine (QEMU based)
runtime/platform-tools/   adb
```

They are fetched directly from Google's repository after you have read and accepted Google's licence in the app, and are
verified against the checksums in `assets/runtime-manifest.json`. They are **not part of the NovaDroid download** and must not
be redistributed. See `docs/LICENSING-AND-GOOGLE.md`.

To reinstall, delete the two folders above and start NovaDroid again.
