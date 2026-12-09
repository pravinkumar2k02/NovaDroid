using System.IO.Compression;
using NovaDroid.Core.Config;
using NovaDroid.Core.Diagnostics;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Tests;

public class PortableLayoutTests
{
    [Fact]
    public void EverythingLivesUnderTheRoot()
    {
        using var temp = new TempFolder();
        var layout = new PortableLayout(temp.Combine("NovaDroid") + Path.DirectorySeparatorChar);
        Assert.False(layout.Root.EndsWith(Path.DirectorySeparatorChar));

        var paths = new[]
        {
            layout.RuntimeDir, layout.EmulatorExe, layout.AdbExe, layout.AndroidDir, layout.SystemImagesDir, layout.AssetsDir,
            layout.HelperJar, layout.RuntimeManifest, layout.SettingsFile, layout.InstancesFile, layout.KeyMapsDir, layout.DataDir,
            layout.AvdHome, layout.UserDir, layout.TempDir, layout.EngineTempDir, layout.DownloadsDir, layout.SharedDir,
            layout.ScreenshotsDir, layout.BackupsDir, layout.LogsDir, layout.CrashDir, layout.AvdDir("nova1"), layout.AvdIni("nova1"),
        };
        Assert.All(paths, p => Assert.StartsWith(layout.Root + Path.DirectorySeparatorChar, p));
    }

    [Fact]
    public void ThePortableFolderIsCreatedOnDemand()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        layout.EnsureDirectories();
        foreach (var name in new[] { "runtime", "android", "assets", "config", "data", "logs" })
            Assert.True(Directory.Exists(Path.Combine(layout.Root, name)), name);
        Assert.True(Directory.Exists(Path.Combine(layout.AndroidDir, "platforms")));   // the engine insists on these
        layout.EnsureDirectories();                                                    // and it is safe to repeat
    }

    [Fact]
    public void MovingTheFolderMovesEveryPath()
    {
        using var temp = new TempFolder();
        var before = new PortableLayout(temp.Combine("A"));
        var after = new PortableLayout(temp.Combine("B"));
        Assert.Equal(Path.GetRelativePath(before.Root, before.AvdDir("x")), Path.GetRelativePath(after.Root, after.AvdDir("x")));
        Assert.StartsWith(after.Root, after.AvdDir("x"));
    }

    [Fact]
    public void RiskyLocationsAreReportedBeforeTheyCauseTrouble()
    {
        var plain = new PortableLayout(@"C:\NovaDroid").LocationWarnings().Where(w => !w.Contains("drive is formatted")).ToList();
        Assert.True(plain.Count == 0, string.Join("; ", plain));
        Assert.Contains(new PortableLayout(@"C:\Users\x\OneDrive\NovaDroid").LocationWarnings(), w => w.Contains("cloud-synced"));
        Assert.Contains(new PortableLayout(@"C:\Dropbox\NovaDroid").LocationWarnings(), w => w.Contains("cloud-synced"));
        Assert.Contains(new PortableLayout(@"C:\Users\José\NovaDroid").LocationWarnings(), w => w.Contains("non-English"));
        Assert.Contains(new PortableLayout(@"C:\" + new string('a', 120)).LocationWarnings(), w => w.Contains("very long"));
    }

    [Collection("environment")]
    public class Locating
    {
        [Fact]
        public void TheRootCanBeOverriddenForTests()
        {
            var original = Environment.GetEnvironmentVariable(PortableLayout.RootOverrideVariable);
            try
            {
                using var temp = new TempFolder();
                Environment.SetEnvironmentVariable(PortableLayout.RootOverrideVariable, temp.Root);
                Assert.Equal(temp.Root, PortableLayout.Locate().Root);

                Environment.SetEnvironmentVariable(PortableLayout.RootOverrideVariable, null);
                Assert.Equal(Path.GetDirectoryName(Environment.ProcessPath), PortableLayout.Locate().Root);
            }
            finally
            {
                Environment.SetEnvironmentVariable(PortableLayout.RootOverrideVariable, original);
            }
        }
    }
}

public class ConfigStoreTests
{
    [Fact]
    public void NewDevicesDefaultToTheSafestChoices()
    {
        var instance = new InstanceConfig();
        Assert.False(instance.Microphone);
        Assert.Equal(CameraMode.None, instance.Camera);
        Assert.True(instance.HardwareAcceleration);
        Assert.True(new AppSettings().ShareClipboard);
        Assert.False(new AppSettings().StartAndroidOnLaunch);
    }

    [Fact]
    public void SettingsAndInstancesRoundTripAsReadableJson()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        var store = new ConfigStore(layout);
        store.SaveInstances([Fakes.Instance(i => { i.Gpu = GpuMode.Software; i.Network = NetworkMode.MobileData; i.Width = 1080; })]);
        store.SaveSettings(new AppSettings { Theme = AppTheme.Light, SelectedInstanceId = "nova1" });

        var text = File.ReadAllText(layout.InstancesFile);
        Assert.Contains("\"gpu\": \"Software\"", text);      // names, not numbers, so a person can edit it
        Assert.Contains("\"network\": \"MobileData\"", text);
        Assert.False(File.Exists(layout.InstancesFile + ".tmp"));

        var instance = Assert.Single(store.LoadInstances());
        Assert.Equal((GpuMode.Software, NetworkMode.MobileData, 1080), (instance.Gpu, instance.Network, instance.Width));
        Assert.Null(instance.Height);
        Assert.Equal((AppTheme.Light, "nova1"), (store.LoadSettings().Theme, store.LoadSettings().SelectedInstanceId));
    }

    [Fact]
    public void HandEditedFilesAreForgiven()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        Directory.CreateDirectory(layout.ConfigDir);
        File.WriteAllText(layout.SettingsFile, "{ // dark is nicer\n \"THEME\": \"light\", \"shareClipboard\": false, }");
        var settings = new ConfigStore(layout).LoadSettings();
        Assert.Equal(AppTheme.Light, settings.Theme);
        Assert.False(settings.ShareClipboard);
    }

    [Fact]
    public void AMissingFileGivesDefaults()
    {
        using var temp = new TempFolder();
        var store = new ConfigStore(temp.Layout());
        Assert.Empty(store.LoadInstances());
        Assert.Equal(AppTheme.Dark, store.LoadSettings().Theme);
    }

    [Fact]
    public void ACorruptFileIsKeptNotOverwritten()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        Directory.CreateDirectory(layout.ConfigDir);
        File.WriteAllText(layout.InstancesFile, "{ this is not json");

        Assert.Empty(new ConfigStore(layout).LoadInstances());
        var kept = Assert.Single(Directory.GetFiles(layout.ConfigDir, "instances.json.corrupt-*"));
        Assert.Equal("{ this is not json", File.ReadAllText(kept));
    }
}

public class LogTests
{
    [Fact]
    public void EntriesAreWrittenLocallyAsOneJsonObjectPerLine()
    {
        using var temp = new TempFolder();
        Log.Initialize(temp.Combine("logs"));
        var marker = "unit-test-" + Guid.NewGuid().ToString("N");
        LogEntry? seen = null;
        void Handler(LogEntry e) { if (e.Message.Contains(marker)) seen = e; }
        Log.Written += Handler;
        try
        {
            Log.Warn("test", marker, new InvalidOperationException("boom"));
        }
        finally
        {
            Log.Written -= Handler;
        }

        Assert.Equal(LogLevel.Warn, seen?.Level);
        Assert.Contains(Log.Snapshot(), e => e.Message == marker);
        var line = File.ReadAllLines(Log.CurrentFile!).Single(l => l.Contains(marker));
        Assert.StartsWith("{", line);
        Assert.Contains("boom", line);
    }

    [Fact]
    public void AccessTokensNeverReachTheLog()
    {
        using var temp = new TempFolder();
        Log.Initialize(temp.Combine("logs"));
        Log.Warn("input", "The token `Bearer QBJY/Sz5yOzVMO3lU3poPTlN9X/9x+wsB==` is invalid", new Exception("Bearer abc123.def-456"));

        var text = File.ReadAllText(Log.CurrentFile!);
        Assert.DoesNotContain("QBJY", text);
        Assert.DoesNotContain("abc123", text);
        Assert.Contains("Bearer ***", text);
    }

    [Fact]
    public void OldLogsAreCleanedUp()
    {
        using var temp = new TempFolder();
        var folder = temp.Combine("logs");
        Directory.CreateDirectory(folder);
        var old = Path.Combine(folder, "novadroid-20200101.log");
        var recent = Path.Combine(folder, "novadroid-20991231.log");
        File.WriteAllText(old, "x");
        File.WriteAllText(recent, "x");
        File.SetLastWriteTime(old, DateTime.Now.AddDays(-40));

        Log.Initialize(folder);
        Assert.False(File.Exists(old));
        Assert.True(File.Exists(recent));
    }
}

public class SystemReportTests
{
    [Theory]
    [InlineData(@"opened C:\Users\jane.doe\NovaDroid\x.log")]
    [InlineData(@"opened C:\\Users\\jane.doe\\NovaDroid\\x.log")]
    [InlineData("opened C:/Users/jane.doe/NovaDroid/x.log")]
    public void AccountNamesAreRemovedFromPaths(string text)
    {
        var result = SystemReport.Redact(text, @"C:\Users\jane.doe", "jane.doe", "LAPTOP-123");
        Assert.DoesNotContain("jane", result);
        Assert.Contains("%USERPROFILE%", result);
    }

    [Fact]
    public void NamesAreRemovedAnywhereButTinyOnesAreLeftAlone()
    {
        Assert.Equal("login as <user> on <computer>", SystemReport.Redact("login as ALICE on Desk-01", @"C:\x", "alice", "desk-01"));
        // "al" would also match inside "also".
        Assert.Equal("also", SystemReport.Redact("also", @"C:\Users\al", "al", "pc"));
    }

    [Fact]
    public void TheBundleHoldsLogsAndSettingsButNeverUserData()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        layout.EnsureDirectories();
        var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        File.WriteAllText(Path.Combine(layout.LogsDir, "novadroid-20991231.log"), $"from {profile}\\x");
        File.WriteAllText(Path.Combine(layout.CrashDir, "crash.txt"), "crashed");
        File.WriteAllText(layout.SettingsFile, "{}");
        File.WriteAllBytes(Path.Combine(layout.ScreenshotsDir, "private.png"), [1]);
        File.WriteAllBytes(Path.Combine(layout.SharedDir, "secret.docx"), [1]);
        File.WriteAllBytes(Path.Combine(layout.BackupsDir, "all-my-data.novabackup"), [1]);
        Directory.CreateDirectory(layout.AvdDir("nova1"));
        File.WriteAllBytes(Path.Combine(layout.AvdDir("nova1"), "userdata-qemu.img"), [1]);

        var file = SystemReport.Export(layout, Fakes.Host(), "9.9.9");
        using var zip = ZipFile.OpenRead(file);
        var names = zip.Entries.Select(e => e.FullName).ToList();

        Assert.Contains("system.txt", names);
        Assert.Contains("logs/novadroid-20991231.log", names);
        Assert.Contains("logs/crashes/crash.txt", names);
        Assert.Contains("config/settings.json", names);
        Assert.DoesNotContain(names, n => n.Contains("png") || n.Contains("docx") || n.Contains("novabackup") || n.Contains("userdata"));

        using var reader = new StreamReader(zip.GetEntry("logs/novadroid-20991231.log")!.Open());
        var log = reader.ReadToEnd();
        Assert.DoesNotContain(profile, log, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("%USERPROFILE%", log);

        using var system = new StreamReader(zip.GetEntry("system.txt")!.Open());
        Assert.Contains("NovaDroid 9.9.9", system.ReadToEnd());
    }

    [Fact]
    public void ChecksSayWhatIsMissing()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        layout.EnsureDirectories();

        var empty = SystemReport.Checks(layout, Fakes.Host()).ToDictionary(c => c.Name);
        Assert.Equal(CheckState.Fail, empty["Android engine"].State);
        Assert.Equal(CheckState.Fail, empty["System images"].State);
        Assert.Equal(CheckState.Pass, empty["Hardware virtualization"].State);

        var arm = SystemReport.Checks(layout, Fakes.Host(architecture: System.Runtime.InteropServices.Architecture.Arm64))
            .Single(c => c.Name == "Processor architecture");
        Assert.Equal(CheckState.Fail, arm.State);

        var off = SystemReport.Checks(layout, Fakes.Host(virtualization: VirtualizationState.FeatureDisabled))
            .Single(c => c.Name == "Hardware virtualization");
        Assert.Equal(CheckState.Fail, off.State);
        Assert.Contains("Windows Hypervisor Platform", off.Detail);

        Directory.CreateDirectory(layout.EmulatorDir);
        File.WriteAllText(layout.EmulatorExe, "");
        Assert.Equal(CheckState.Pass, SystemReport.Checks(layout, Fakes.Host()).Single(c => c.Name == "Android engine").State);
    }

    [Fact]
    public void ExceptionsCarryAdviceSeparately()
    {
        var plain = new NovaDroidException("It broke");
        Assert.Equal("It broke", plain.FullMessage);
        var advised = new NovaDroidException("It broke", "Try again");
        Assert.Equal("It broke\n\nTry again", advised.FullMessage);
        Assert.Same(plain, new NovaDroidException("outer", null, plain).InnerException);
    }
}
