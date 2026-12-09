# android/

This folder is the Android SDK root that the emulator engine uses. NovaDroid downloads the Android system image you choose
into `android/system-images/` the first time you run it (and any other image you add later from **Settings → Get Android images…**).

```
android/system-images/android-36/default/x86_64/                 Android 16, open source (AOSP)
android/system-images/android-36/google_apis/x86_64/             optional: with Google APIs
android/system-images/android-36/google_apis_playstore/x86_64/   optional: with Google Play
```

Images come directly from Google after you accept Google's licence; they are **not part of the NovaDroid download** and must not
be redistributed. Your Android instances (their disks and app data) are not here; they live under `data/avd/`.
