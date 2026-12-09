using System.IO.Compression;

namespace NovaDroid.Core.Guest;

public sealed record ApkInfo(
    string Path,
    string PackageName,
    string VersionName,
    long VersionCode,
    int MinSdk,
    string? SplitName,
    IReadOnlyList<string> Abis,
    long SizeBytes);

/// <summary>What the target Android instance can accept.</summary>
public sealed record DeviceProfile(int ApiLevel, IReadOnlyList<string> Abis);

public sealed record ApkProblem(string Title, string Explanation);

/// <summary>Checks an APK before it is handed to Android, so failures can be explained plainly.</summary>
public static class ApkInspector
{
    private const long MaxManifestBytes = 8 * 1024 * 1024;

    public static ApkInfo Read(string path)
    {
        if (!File.Exists(path)) throw new NovaDroidException($"The file '{System.IO.Path.GetFileName(path)}' no longer exists.");
        try
        {
            using var zip = ZipFile.OpenRead(path);
            var manifestEntry = zip.GetEntry("AndroidManifest.xml")
                                ?? throw Invalid(path, "It has no AndroidManifest.xml.");
            if (manifestEntry.Length > MaxManifestBytes) throw Invalid(path, "Its manifest is implausibly large.");

            using var buffer = new MemoryStream();
            using (var stream = manifestEntry.Open()) stream.CopyTo(buffer);
            var elements = BinaryXml.Parse(buffer.ToArray());
            var manifest = elements.FirstOrDefault(e => e.Name == "manifest" && e.Depth == 1)
                           ?? throw Invalid(path, "Its manifest has no <manifest> element.");
            var packageName = manifest.Attributes.GetValueOrDefault("package") ?? "";
            if (!IsValidPackageName(packageName)) throw Invalid(path, "It has no valid package name.");

            var usesSdk = elements.FirstOrDefault(e => e.Name == "uses-sdk" && e.Depth == 2);
            int.TryParse(usesSdk?.Attributes.GetValueOrDefault("minSdkVersion"), out var minSdk);
            long.TryParse(manifest.Attributes.GetValueOrDefault("versionCode"), out var versionCode);

            var abis = zip.Entries
                .Select(e => e.FullName.Split('/'))
                .Where(p => p.Length == 3 && p[0] == "lib" && p[2].EndsWith(".so", StringComparison.Ordinal))
                .Select(p => p[1])
                .Distinct()
                .OrderBy(a => a, StringComparer.Ordinal)
                .ToList();

            return new ApkInfo(path, packageName, manifest.Attributes.GetValueOrDefault("versionName") ?? "",
                versionCode, Math.Max(1, minSdk), manifest.Attributes.GetValueOrDefault("split"), abis,
                new FileInfo(path).Length);
        }
        catch (InvalidDataException ex)
        {
            throw new NovaDroidException($"'{System.IO.Path.GetFileName(path)}' is not a valid APK.",
                "The file is damaged or is not an Android app. Download it again from a source you trust.", ex);
        }
    }

    private static NovaDroidException Invalid(string path, string detail) =>
        new($"'{System.IO.Path.GetFileName(path)}' is not a valid APK. {detail}",
            "Choose an Android app package (.apk).");

    public static bool IsValidPackageName(string name) =>
        name.Length is > 0 and <= 255 && name.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '.') && name[0] != '.';

    /// <summary>Returns the first reason this APK cannot run on the device, or null.</summary>
    public static ApkProblem? Check(ApkInfo apk, DeviceProfile device, long freeBytes = long.MaxValue)
    {
        if (apk.MinSdk > device.ApiLevel)
            return new ApkProblem("Needs a newer Android version",
                $"The app requires Android API {apk.MinSdk}; this instance provides API {device.ApiLevel}.");

        if (apk.Abis.Count > 0 && !apk.Abis.Any(device.Abis.Contains))
        {
            var arm = apk.Abis.Any(a => a.StartsWith("arm", StringComparison.Ordinal));
            var only32 = apk.Abis.All(a => a is "armeabi" or "armeabi-v7a" or "x86");
            var advice = only32
                ? "It only contains 32-bit code, and this Android image runs 64-bit apps only."
                : arm && !device.Abis.Contains("arm64-v8a")
                    ? "It only contains ARM code. Create an instance with a Google APIs or Google Play image, which can translate 64-bit ARM apps."
                    : "None of its processor architectures match this instance.";
            return new ApkProblem("Unsupported processor architecture",
                $"The app is built for {string.Join(", ", apk.Abis)}; this instance supports {string.Join(", ", device.Abis)}. {advice}");
        }

        // Android needs room for the APK plus extracted and compiled code.
        if (freeBytes < apk.SizeBytes * 2 + 50L * 1024 * 1024)
            return new ApkProblem("Not enough storage",
                $"The app needs about {(apk.SizeBytes * 2) / 1e6:0} MB but the instance has {freeBytes / 1e6:0} MB free.");

        return null;
    }

    public static bool IsBundle(string path) =>
        System.IO.Path.GetExtension(path).ToLowerInvariant() is ".apks" or ".xapk" or ".apkm";

    /// <summary>Unpacks a split-app bundle, leaving out processor-specific parts the device cannot use.</summary>
    public static IReadOnlyList<string> ExtractBundle(string bundle, string workDirectory, DeviceProfile device)
    {
        var result = new List<string>();
        try
        {
            using var zip = ZipFile.OpenRead(bundle);
            Directory.CreateDirectory(workDirectory);
            var index = 0;
            foreach (var entry in zip.Entries.Where(e => e.FullName.EndsWith(".apk", StringComparison.OrdinalIgnoreCase)))
            {
                var name = entry.Name.ToLowerInvariant();
                var abi = new[] { "arm64_v8a", "armeabi_v7a", "armeabi", "x86_64", "x86" }
                    .FirstOrDefault(a => name.Contains("config." + a + "."));
                if (abi is not null && !device.Abis.Contains(abi == "x86_64" ? "x86_64" : abi.Replace('_', '-'))) continue;

                // Our own file names: entry names inside an untrusted archive are never used as paths.
                var target = System.IO.Path.Combine(workDirectory, $"part{index++}.apk");
                entry.ExtractToFile(target, overwrite: true);
                result.Add(target);
            }
        }
        catch (InvalidDataException ex)
        {
            throw new NovaDroidException($"'{System.IO.Path.GetFileName(bundle)}' is not a readable app bundle.", null, ex);
        }

        if (result.Count == 0)
            throw new NovaDroidException($"'{System.IO.Path.GetFileName(bundle)}' contains no installable APKs for this instance.");
        return result;
    }
}
