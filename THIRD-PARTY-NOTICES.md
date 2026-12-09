# Third-party notices

NovaDroid's own code is MIT-licensed ([LICENSE](LICENSE)). It is built on the open-source components below, which keep their own
licences and copyrights. Licences are given as SPDX identifiers as declared by each project; the authoritative text is the one
published by the project (URLs below). This is a notice, not legal advice.

## Shipped inside NovaDroid.exe / the portable folder

| Component | Version | Licence | Copyright / project |
|---|---|---|---|
| .NET runtime and libraries (self-contained) | 10.x | MIT | .NET Foundation and contributors – https://github.com/dotnet/runtime |
| Avalonia (core, Desktop, Win32, Skia, HarfBuzz, Fluent theme, Remote.Protocol, Native, X11, FreeDesktop, FreeDesktop.AtSpi) | 12.2.1 | MIT | AvaloniaUI and contributors – https://github.com/AvaloniaUI/Avalonia |
| Avalonia.Fonts.Inter (package) and the **Inter** typeface | 12.2.1 | MIT (package); **SIL Open Font License 1.1** (font) | The Inter Project Authors – https://github.com/rsms/inter |
| Avalonia.Angle.Windows.Natives (ANGLE OpenGL ES layer, shipped as `av_libglesv2.dll`) | 2.1.27548 | BSD-3-Clause (ANGLE) | The ANGLE Project Authors / Google – https://chromium.googlesource.com/angle/angle |
| SkiaSharp (+ native Skia for Windows) | 3.119.4 | MIT (bindings); BSD-3-Clause (Skia) | Microsoft Corporation / The Skia Authors – https://github.com/mono/SkiaSharp |
| HarfBuzzSharp (+ native HarfBuzz for Windows) | 8.3.1.3 | MIT | Microsoft Corporation; HarfBuzz authors – https://github.com/harfbuzz/harfbuzz |
| MicroCom.Runtime | 0.11.7 | MIT | AvaloniaUI – https://github.com/kekekeks/MicroCom |
| Tmds.DBus.Protocol | 0.94.1 | MIT | Tom Deseyn – https://github.com/tmds/Tmds.DBus |
| Avalonia.BuildServices | 12.0.0 | MIT | AvaloniaUI (build-time) |
| Google.Protobuf | 3.36.2 | BSD-3-Clause | Google LLC – https://github.com/protocolbuffers/protobuf |
| Grpc.Net.Client, Grpc.Net.Common, Grpc.Core.Api | 2.85.0 | Apache-2.0 | The gRPC Authors – https://github.com/grpc/grpc-dotnet |
| Microsoft.Extensions.DependencyInjection.Abstractions, Microsoft.Extensions.Logging.Abstractions | 8.0.1 | MIT | .NET Foundation and contributors |
| `emulator_controller.proto` (compiled into the gRPC client in `src/NovaDroid.Core/Protos`) | from the Android Emulator source | Apache-2.0 | The Android Open Source Project – https://android.googlesource.com/platform/external/qemu/ |

The Linux/macOS/WebAssembly native-asset packages that NuGet restores for Avalonia are not copied into the Windows release.

Build-time only, not shipped: Grpc.Tools (Apache-2.0, `protoc` and the gRPC plugin), the .NET SDK (MIT).
Test-time only, not shipped: xunit.v3 (Apache-2.0), Microsoft.NET.Test.Sdk (MIT).

## Not shipped; downloaded by each user from Google

| Component | Licence |
|---|---|
| Android Emulator engine (QEMU based) | Android Software Development Kit License Agreement; the engine incorporates QEMU (GPL-2.0 and other licences) and other open-source code, with notices in the downloaded `emulator` folder |
| Android platform tools (adb) | Android Software Development Kit License Agreement (Apache-2.0 for most of the source) |
| Android system images (AOSP; Google APIs; Google Play) | Android Software Development Kit License Agreement; AOSP is mostly Apache-2.0 with GPL-2.0 for the Linux kernel and other components; Google APIs / Google Play images additionally contain Google proprietary software under Google's terms |

NovaDroid does not redistribute these. See [docs/LICENSING-AND-GOOGLE.md](docs/LICENSING-AND-GOOGLE.md).

## Notice for the Inter typeface

Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter). This Font Software is licensed under the SIL Open Font
License, Version 1.1, available at https://openfontlicense.org. The font is used unmodified and is not sold by itself.

## Trademarks

Android and Google Play are trademarks of Google LLC. NovaDroid is an independent project and is not affiliated with, endorsed by or
sponsored by Google. BlueStacks, LDPlayer, Nox and MEmu are the property of their owners and are named in the project brief only as
examples of other products; NovaDroid contains none of their code.
