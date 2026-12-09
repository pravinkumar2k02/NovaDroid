using System.Text.Json;
using NovaDroid.Core.Config;
using NovaDroid.Core.Diagnostics;
using NovaDroid.Core.Guest;

namespace NovaDroid.Core.Tests;

public class BinaryXmlTests
{
    [Fact]
    public void ReadsTheManifestElementsAndAttributes()
    {
        var elements = BinaryXml.Parse(Axml.Manifest("com.example.app", "2.5", 42, 24, split: "config.en"));
        var manifest = Assert.Single(elements, e => e.Name == "manifest");
        Assert.Equal(1, manifest.Depth);
        Assert.Equal("com.example.app", manifest.Attributes["package"]);
        Assert.Equal("2.5", manifest.Attributes["versionName"]);
        Assert.Equal("42", manifest.Attributes["versionCode"]);
        Assert.Equal("config.en", manifest.Attributes["split"]);

        var sdk = Assert.Single(elements, e => e.Name == "uses-sdk");
        Assert.Equal(2, sdk.Depth);
        Assert.Equal("24", sdk.Attributes["minSdkVersion"]);
    }

    [Fact]
    public void RejectsInputThatIsNotCompiledXml()
    {
        Assert.Throws<InvalidDataException>(() => BinaryXml.Parse([]));
        Assert.Throws<InvalidDataException>(() => BinaryXml.Parse("<manifest/>"u8.ToArray()));
    }

    [Fact]
    public void EveryTruncationOfAValidFileIsRejectedOrHarmless()
    {
        var valid = Axml.Manifest("com.example.app");
        for (var length = 0; length < valid.Length; length++)
        {
            // Hostile or damaged input must end in a clean exception, never a crash or an endless loop.
            try { BinaryXml.Parse(valid[..length]); }
            catch (InvalidDataException) { }
        }
    }

    [Fact]
    public void RandomBytesNeverEscapeAsOtherExceptions()
    {
        var valid = Axml.Manifest("com.example.app");
        var random = new Random(1234);
        for (var round = 0; round < 500; round++)
        {
            var damaged = (byte[])valid.Clone();
            for (var i = 0; i < 6; i++) damaged[random.Next(8, damaged.Length)] = (byte)random.Next(256);
            try { BinaryXml.Parse(damaged); }
            catch (InvalidDataException) { }
        }
    }
}

public class ApkInspectorTests
{
    private static string Write(TempFolder temp, string name, byte[] content)
    {
        var path = temp.Combine(name);
        File.WriteAllBytes(path, content);
        return path;
    }

    [Fact]
    public void ReadsPackageVersionSdkAndNativeCode()
    {
        using var temp = new TempFolder();
        var path = Write(temp, "app.apk", Axml.Apk("com.example.game", minSdk: 26, libraryAbis: ["arm64-v8a", "x86_64"]));
        var info = ApkInspector.Read(path);
        Assert.Equal("com.example.game", info.PackageName);
        Assert.Equal("1.0", info.VersionName);
        Assert.Equal(26, info.MinSdk);
        Assert.Equal(["arm64-v8a", "x86_64"], info.Abis);
        Assert.Null(info.SplitName);
    }

    [Fact]
    public void ReportsSplitParts()
    {
        using var temp = new TempFolder();
        var info = ApkInspector.Read(Write(temp, "part.apk", Axml.Apk("com.example.game", split: "config.xxhdpi")));
        Assert.Equal("config.xxhdpi", info.SplitName);
    }

    [Fact]
    public void NonApksGetPlainErrors()
    {
        using var temp = new TempFolder();
        var notZip = Write(temp, "text.apk", "hello"u8.ToArray());
        Assert.Contains("not a valid APK", Assert.Throws<NovaDroidException>(() => ApkInspector.Read(notZip)).Message);

        var noManifest = Write(temp, "empty.apk", Fakes.Zip(("classes.dex", [1])));
        Assert.Contains("AndroidManifest.xml", Assert.Throws<NovaDroidException>(() => ApkInspector.Read(noManifest)).Message);

        var truncated = Axml.Manifest("com.example.app")[..40];
        var broken = Write(temp, "broken.apk", Fakes.Zip(("AndroidManifest.xml", truncated)));
        Assert.Throws<NovaDroidException>(() => ApkInspector.Read(broken));

        Assert.Throws<NovaDroidException>(() => ApkInspector.Read(temp.Combine("missing.apk")));
    }

    [Fact]
    public void ManifestsWithUnsafePackageNamesAreRefused()
    {
        using var temp = new TempFolder();
        var path = Write(temp, "evil.apk", Axml.Apk("com.example; rm -rf /"));
        Assert.Throws<NovaDroidException>(() => ApkInspector.Read(path));
    }

    [Theory]
    [InlineData("com.example.app", true)]
    [InlineData("a", true)]
    [InlineData("com.example.app_2", true)]
    [InlineData("", false)]
    [InlineData(".hidden", false)]
    [InlineData("com example", false)]
    [InlineData("com.example;reboot", false)]
    [InlineData("com.example/../x", false)]
    [InlineData("com.example.\"quote\"", false)]
    public void PackageNamesAreCheckedBeforeTheyReachAShell(string name, bool valid) =>
        Assert.Equal(valid, ApkInspector.IsValidPackageName(name));

    private static readonly DeviceProfile Plain = new(36, ["x86_64"]);
    private static readonly DeviceProfile WithTranslation = new(36, ["x86_64", "arm64-v8a"]);

    private static ApkInfo Info(int minSdk = 21, string[]? abis = null, long size = 1_000_000) =>
        new("x.apk", "com.example", "1", 1, minSdk, null, abis ?? [], size);

    [Fact]
    public void AppsThatNeedANewerAndroidAreExplained()
    {
        var problem = ApkInspector.Check(Info(minSdk: 40), Plain);
        Assert.Equal("Needs a newer Android version", problem?.Title);
        Assert.Contains("API 40", problem!.Explanation);
        Assert.Null(ApkInspector.Check(Info(minSdk: 36), Plain));
    }

    [Fact]
    public void ArchitectureProblemsSuggestTheRightFix()
    {
        Assert.Null(ApkInspector.Check(Info(abis: []), Plain));                          // pure Java or Kotlin
        Assert.Null(ApkInspector.Check(Info(abis: ["x86_64", "arm64-v8a"]), Plain));
        Assert.Null(ApkInspector.Check(Info(abis: ["arm64-v8a"]), WithTranslation));

        var arm = ApkInspector.Check(Info(abis: ["arm64-v8a"]), Plain);
        Assert.Equal("Unsupported processor architecture", arm?.Title);
        Assert.Contains("Google APIs or Google Play image", arm!.Explanation);

        var only32 = ApkInspector.Check(Info(abis: ["armeabi-v7a"]), WithTranslation);
        Assert.Contains("32-bit", only32!.Explanation);
    }

    [Fact]
    public void StorageIsCheckedWithRoomForUnpacking()
    {
        var problem = ApkInspector.Check(Info(size: 100_000_000), Plain, freeBytes: 100_000_000);
        Assert.Equal("Not enough storage", problem?.Title);
        Assert.Null(ApkInspector.Check(Info(size: 100_000_000), Plain, freeBytes: 2_000_000_000));
    }

    [Theory]
    [InlineData("game.apks", true)]
    [InlineData("GAME.XAPK", true)]
    [InlineData("game.apkm", true)]
    [InlineData("game.apk", false)]
    [InlineData("game.zip", false)]
    public void BundlesAreRecognisedByExtension(string name, bool bundle) =>
        Assert.Equal(bundle, ApkInspector.IsBundle(name));

    [Fact]
    public void BundlesKeepOnlyTheKindsOfPartsTheDeviceCanUse()
    {
        using var temp = new TempFolder();
        var bundle = Write(temp, "app.apks", Fakes.Zip(
            ("base.apk", [1]), ("split_config.arm64_v8a.apk", [2]), ("split_config.x86_64.apk", [3]),
            ("split_config.armeabi_v7a.apk", [4]), ("split_config.en.apk", [5]), ("toc.pb", [6])));

        var files = ApkInspector.ExtractBundle(bundle, temp.Combine("work"), Plain);
        Assert.Equal(3, files.Count);
        Assert.Equal([[(byte)1], [(byte)3], [(byte)5]], files.Select(File.ReadAllBytes).ToArray());
    }

    [Fact]
    public void BundleEntryNamesAreNeverUsedAsPaths()
    {
        using var temp = new TempFolder();
        var bundle = Write(temp, "evil.apks", Fakes.Zip(("../../escaped.apk", [1])));
        var work = temp.Combine("a", "b", "work");

        var files = ApkInspector.ExtractBundle(bundle, work, Plain);
        Assert.All(files, f => Assert.StartsWith(work, f));
        Assert.False(File.Exists(temp.Combine("escaped.apk")));
        Assert.False(File.Exists(temp.Combine("a", "escaped.apk")));
    }

    [Fact]
    public void BundlesWithNothingInstallableAreRefused()
    {
        using var temp = new TempFolder();
        var empty = Write(temp, "empty.apks", Fakes.Zip(("readme.txt", [1])));
        Assert.Throws<NovaDroidException>(() => ApkInspector.ExtractBundle(empty, temp.Combine("w1"), Plain));
        var notZip = Write(temp, "bad.apks", "nope"u8.ToArray());
        Assert.Throws<NovaDroidException>(() => ApkInspector.ExtractBundle(notZip, temp.Combine("w2"), Plain));
    }
}

public class AppManagerParsingTests
{
    [Fact]
    public void SuccessNeedsBothTheExitCodeAndTheWord()
    {
        Assert.True(AppManager.InterpretInstall(0, "Performing Streamed Install\nSuccess\n", "a.b").Success);
        Assert.False(AppManager.InterpretInstall(1, "Success", "a.b").Success);
        Assert.False(AppManager.InterpretInstall(0, "Performing Streamed Install\n", "a.b").Success);
    }

    [Theory]
    [InlineData("INSTALL_FAILED_INSUFFICIENT_STORAGE", "Not enough storage")]
    [InlineData("INSTALL_FAILED_NO_MATCHING_ABIS", "Unsupported processor architecture")]
    [InlineData("INSTALL_FAILED_OLDER_SDK", "Needs a newer Android version")]
    [InlineData("INSTALL_FAILED_UPDATE_INCOMPATIBLE", "Signature differs from the installed copy")]
    [InlineData("INSTALL_FAILED_VERSION_DOWNGRADE", "A newer version is installed")]
    [InlineData("INSTALL_FAILED_MISSING_SPLIT", "Missing dependencies")]
    [InlineData("INSTALL_PARSE_FAILED_NO_CERTIFICATES", "Invalid APK")]
    [InlineData("INSTALL_FAILED_SOMETHING_NEW", "Installation failed")]
    public void FailureCodesBecomeReadableTitles(string code, string title)
    {
        var result = AppManager.InterpretInstall(1, $"adb: failed to install x.apk: Failure [{code}: details]", "a.b");
        Assert.False(result.Success);
        Assert.Equal(title, result.Title);
        Assert.Contains(code, result.Detail);
    }

    [Fact]
    public void UnknownFailuresShowAndroidsOwnWords()
    {
        var result = AppManager.InterpretInstall(1, "something odd happened", "a.b");
        Assert.Equal("Installation failed", result.Title);
        Assert.Contains("something odd happened", result.Detail);
        Assert.Contains("no reason", AppManager.InterpretInstall(1, "", "a.b").Detail);
    }

    [Fact]
    public void FreeSpaceIsReadFromDf()
    {
        var parsed = AppManager.ParseDf("Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-5 8123456 412345 7700000 5% /data\n");
        Assert.Equal((8123456L * 1024, 412345L * 1024, 7700000L * 1024), parsed);
        Assert.Null(AppManager.ParseDf("df: /data: No such file"));
    }

    [Fact]
    public void TheHelperLineBecomesAnApp()
    {
        const string line = """{"package":"com.a.b","totalBytes":123456,"label":"Café","activity":"com.a.b.Main","version":"2.1","system":false,"apkBytes":5000,"icon":"AAA="}""";
        var app = JsonSerializer.Deserialize<InstalledApp>(line, ConfigStore.Json)!;
        Assert.Equal(("com.a.b", "Café", "com.a.b.Main", "2.1"), (app.Package, app.Label, app.Activity, app.Version));
        Assert.Equal((123456L, 5000L, false), (app.TotalBytes, app.ApkBytes, app.System));

        var withoutSize = JsonSerializer.Deserialize<InstalledApp>("""{"package":"x","label":"X"}""", ConfigStore.Json)!;
        Assert.Equal(-1, withoutSize.TotalBytes);
    }
}

public class FileSharingTests
{
    [Theory]
    [InlineData("/sdcard", "/sdcard")]
    [InlineData("/sdcard/Download", "/sdcard/Download")]
    [InlineData("/sdcard/Download/", "/sdcard/Download")]
    [InlineData("/sdcard/../sdcard/Pictures", "/sdcard/Pictures")]
    [InlineData("/sdcard/Download/../../etc", "/sdcard")]
    [InlineData("/data/data/com.example", "/sdcard")]
    [InlineData("/sdcardevil", "/sdcard")]
    [InlineData("", "/sdcard")]
    [InlineData("/sdcard/a/./b", "/sdcard/a/b")]
    public void OnlySharedStorageIsReachable(string input, string expected) =>
        Assert.Equal(expected, FileSharing.Normalize(input));

    [Fact]
    public void ListingPutsFoldersFirstAndSkipsNoise()
    {
        var entries = FileSharing.ParseListing(
            "regular file|1234|1700000100|b.txt\ndirectory|4096|1700000000|Pictures\nstat: junk line\nregular file|5|1700000200|a|b.txt\r\ndirectory|4096|1700000000|alpha\n",
            "/sdcard");
        Assert.Equal(["alpha", "Pictures", "a|b.txt", "b.txt"], entries.Select(e => e.Name));
        Assert.True(entries[0].IsDirectory);
        Assert.Equal("/sdcard/Pictures", entries[1].Path);
        Assert.Equal(1234, entries.Single(e => e.Name == "b.txt").Size);
        Assert.Equal(DateTimeOffset.FromUnixTimeSeconds(1700000100), entries.Single(e => e.Name == "b.txt").Modified);
    }
}

public class AdbQuotingTests
{
    [Theory]
    [InlineData("plain", "'plain'")]
    [InlineData("it's", "'it'\\''s'")]
    [InlineData("; rm -rf /", "'; rm -rf /'")]
    [InlineData("$(reboot)", "'$(reboot)'")]
    [InlineData("", "''")]
    public void ValuesCanNeverBecomeCommands(string value, string expected) =>
        Assert.Equal(expected, AdbClient.Quote(value));

    [Fact]
    public void CombinedOutputKeepsBothStreams()
    {
        Assert.Equal("out", new CommandResult(0, "out", "").Combined);
        Assert.Equal("out\nerr", new CommandResult(1, "out", "err").Combined);
        Assert.False(new CommandResult(1, "", "").Succeeded);
    }
}

public class NetworkDiagnosticsTests
{
    private const string Healthy = """
        Active default network: 100
        NetworkAgentInfo{network{100}  handle{1} ni{WIFI CONNECTED} Score{60} capabilities{INTERNET&NOT_METERED&VALIDATED}}
        NetworkAgentInfo{network{101}  handle{2} ni{MOBILE} capabilities{INTERNET}}
        """;

    [Fact]
    public void ValidatedMeansTheActiveNetworkIsValidated()
    {
        Assert.True(NetworkDiagnostics.ParseValidated(Healthy));
        Assert.False(NetworkDiagnostics.ParseValidated(Healthy.Replace("&VALIDATED", "")));
        Assert.False(NetworkDiagnostics.ParseValidated(Healthy.Replace("Active default network: 100", "Active default network: 101")));
        Assert.False(NetworkDiagnostics.ParseValidated("Active default network: none"));
        Assert.False(NetworkDiagnostics.ParseValidated(""));
    }

    [Fact]
    public void ProbeOutputIsSummarised()
    {
        var ok = NetworkDiagnostics.ParseProbe("DNS 142.250.1.1 23\nHTTP 204 150\n");
        Assert.Equal("resolved to 142.250.1.1 in 23 ms", ok.Dns);
        Assert.Equal(204, ok.HttpCode);
        Assert.Null(ok.Error);

        var failed = NetworkDiagnostics.ParseProbe("ERR java.net.UnknownHostException: gstatic");
        Assert.Null(failed.Dns);
        Assert.Contains("UnknownHostException", failed.Error);
    }
}
