# Licensing, redistribution and Google

Read this before sharing NovaDroid or using it for anything other than testing apps. It is a description of how
NovaDroid is built, **not legal advice**.

## What the NovaDroid download contains

Only code written for this project plus open-source libraries (listed in [THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md)):

* `NovaDroid.exe`, a single native program (nothing else needs to be installed)
* `assets/nova-helper.jar` – a small helper written for this project (source: `src/guest/helper`)
* `assets/runtime-manifest.json` – the list of files to fetch from Google, with sizes and SHA-1 checksums

It does **not** contain the Android Emulator, adb, or any Android system image.

## What is downloaded, from where, and under what licence

Opening the setup page reads Google's lists of system images from `dl.google.com/android/repository`, so newer Android
versions than those below can be offered. On first run NovaDroid downloads these directly from the same place to the
user's own PC:

| Component | Package pinned in the manifest | Licence |
|---|---|---|
| Android Emulator engine (QEMU based) | emulator 37.3.10 | Android Software Development Kit License Agreement |
| Platform tools (adb) | 37.0.3 | same |
| Android 16 AOSP image (default) | `system-images;android-36;default;x86_64` r2 | same |
| Android 16 + Google APIs (optional) | `…google_apis;x86_64` r7 | same |
| Android 16 + Google Play (optional) | `…google_apis_playstore;x86_64` r7 | same |

NovaDroid fetches Google's licence text, shows it in full, and does not download anything until the user ticks
"I have read the licence and I accept it". The acceptance is stored in `config/settings.json` together with a SHA-256
of the exact text; if Google changes the text, it is asked again. The files are verified against the pinned SHA-1
before being unpacked.

## The caveat that matters

Google's Android SDK licence is written around **developing applications for Android**. As we read it, it grants the
right to use the SDK components to develop applications for compatible implementations of Android and does not allow
redistributing them. Consequences:

1. **NovaDroid does not ship, mirror or re-host any Google file.** Each user downloads their own copy after accepting
   the licence themselves. A portable folder you have already populated (the `runtime/` and `android/` folders) is a
   copy of Google's files; do not hand that on to other people. Share the NovaDroid release zip instead.
2. **NovaDroid is a good fit for app development and testing.** Whether using the same files as a general-purpose
   "play Android apps on Windows" tool is within the licence is a question for the licence text and, if it matters
   to you, a lawyer, not something NovaDroid can decide. The Google APIs and Google Play images are described by Google
   as being for app development and testing; the in-app text says so.
3. A route that would avoid the question is an Android image built from AOSP by the user. NovaDroid lists whatever
   images it finds under `android/system-images/` (the `SystemImage` scan), so this may work, but it has not been
   tried and is not a supported path in 0.1.0.

The machine NovaDroid was developed on had already accepted `android-sdk-license` through Android Studio on
2026-10-23. NovaDroid's own acceptance flow was exercised in 0.1.0 by the `setup` command of the end-to-end tool, not by
clicking through the Setup page on a clean PC. With 0.4.0 the Setup page was used once for a real download (see
[TEST-RESULTS.md](TEST-RESULTS.md)).

## Google accounts, Play and certification

NovaDroid follows these rules and the code has no path around them:

* It does **not** bypass Google certification, disable or spoof Play Integrity, or spoof device certification.
* It does **not** extract, copy or repackage Google apps from any device or image, and does not redistribute Google packages.
* It has **no login screen of its own**. If the user chooses the Google Play image, signing in happens inside Android
  through Google's own components. NovaDroid never sees, stores or intercepts the credentials.
* It makes **no claim of Play certification**. Google's official emulator images with Play are not "certified devices";
  some apps (banking, games with anti-cheat, apps using Play Integrity) refuse to run on emulators. That is Google's and
  those apps' decision and is not worked around.
* **Google sign-in and the Play Store are NOT TESTED** in this release. The Google APIs and Play images have not been
  booted by NovaDroid's tests.

## Android apps you install

APKs are third-party software with their own licences. NovaDroid checks that a file is a structurally valid APK and
that it can run on the instance, and Android's package installer verifies signatures. NovaDroid does not scan for
malware and does not make an untrusted APK safe; install apps only from sources you trust. Android runs inside a
virtual machine with no access to Windows files other than those you explicitly send through the File sharing page.
