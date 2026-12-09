using System.Diagnostics;
using System.IO.Compression;
using System.Net;
using System.Net.Sockets;
using NovaDroid.Core.Config;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Tests;

public class EngineArgumentsTests
{
    private static readonly LaunchPorts Ports = new(5700, 8700);

    private static List<string> Build(Action<InstanceConfig>? change = null, bool wifi = true, bool hardware = true,
        bool accelerate = true, bool wipe = false) =>
        EngineArguments.Build(Fakes.Instance(change), Ports, wifi, hardware, accelerate, wipe);

    private static string After(List<string> args, string flag) => args[args.IndexOf(flag) + 1];

    [Fact]
    public void TheEngineIsLockedDownByDefault()
    {
        var args = Build();
        Assert.Contains("-no-window", args);          // our own window shows the screen
        Assert.Contains("-no-metrics", args);         // no telemetry leaves the PC
        Assert.Contains("-grpc-use-token", args);     // the control port needs a secret
        Assert.Equal("5700,5701", After(args, "-ports"));
        Assert.Equal("8700", After(args, "-grpc"));
        Assert.DoesNotContain("-allow-host-audio", args);   // the microphone stays closed
    }

    [Fact]
    public void TheMicrophoneNeedsAnExplicitOptIn()
    {
        Assert.Contains("-allow-host-audio", Build(i => i.Microphone = true));
        Assert.DoesNotContain("-allow-host-audio", Build(i => { i.Microphone = true; i.Audio = false; }));
        Assert.Contains("-no-audio", Build(i => i.Audio = false));
    }

    [Fact]
    public void GraphicsAndAccelerationFollowTheAttempt()
    {
        Assert.Equal("host", After(Build(hardware: true), "-gpu"));
        Assert.Equal("swiftshader_indirect", After(Build(hardware: false), "-gpu"));
        Assert.Equal("auto", After(Build(accelerate: true), "-accel"));
        Assert.Equal("off", After(Build(accelerate: false), "-accel"));
    }

    [Fact]
    public void WifiAndBluetoothFeaturesAreChosenPerAttempt()
    {
        Assert.Equal("-BluetoothEmulation", After(Build(wifi: true), "-feature"));
        Assert.Equal("-VirtioWifi,-BluetoothEmulation", After(Build(wifi: false), "-feature"));
    }

    [Fact]
    public void OptionalFlagsAppearOnlyWhenAsked()
    {
        Assert.Contains("-wipe-data", Build(wipe: true));
        Assert.DoesNotContain("-wipe-data", Build());
        Assert.Contains("-no-snapshot", Build(i => i.ColdBoot = true));
        Assert.DoesNotContain("-no-snapshot", Build(i => i.ColdBoot = false));
    }

    [Fact]
    public void DnsServersMustBeAddresses()
    {
        Assert.Equal("8.8.8.8,1.1.1.1", After(Build(i => i.DnsServers = "8.8.8.8, 1.1.1.1"), "-dns-server"));
        Assert.DoesNotContain("-dns-server", Build(i => i.DnsServers = "8.8.8.8; calc.exe"));
        Assert.DoesNotContain("-dns-server", Build(i => i.DnsServers = "  "));
        Assert.False(EngineArguments.IsDnsList("dns.google"));
        Assert.True(EngineArguments.IsDnsList("2001:4860:4860::8888"));
    }

    [Fact]
    public void FailedStartsFallBackInOrder()
    {
        Assert.Equal([(true, true), (false, true), (false, false)], EngineArguments.Attempts(Fakes.Instance()));
        Assert.Equal([(true, false), (false, false)], EngineArguments.Attempts(Fakes.Instance(i => i.Gpu = GpuMode.Software)));
        Assert.Equal([(true, true), (true, false)], EngineArguments.Attempts(Fakes.Instance(i => i.Network = NetworkMode.WiFi)));
        Assert.Equal([(false, true)], EngineArguments.Attempts(Fakes.Instance(i => { i.Network = NetworkMode.MobileData; i.Gpu = GpuMode.Hardware; })));
    }

    [Fact]
    public void WifiIsSkippedOnAMachineWhereItFailed()
    {
        var failedHere = Fakes.Instance(i => i.WifiFailedOnMachine = Environment.MachineName);
        Assert.False(EngineArguments.UseWifi(failedHere));
        Assert.True(EngineArguments.UseWifi(Fakes.Instance(i => i.WifiFailedOnMachine = "SOME-OTHER-PC")));   // a moved folder tries again
        Assert.True(EngineArguments.UseWifi(Fakes.Instance(i => { i.WifiFailedOnMachine = Environment.MachineName; i.Network = NetworkMode.WiFi; })));
    }

    [Fact]
    public void EveryBootStageHasText()
    {
        foreach (var stage in Enum.GetValues<BootStage>())
            Assert.False(string.IsNullOrWhiteSpace(EngineArguments.StageText(stage)));
    }

    [Theory]
    [InlineData("WHPX: failed to initialise", "Windows Hypervisor Platform")]
    [InlineData("qemu: Not enough memory to start", "short of memory")]
    [InlineData("No space left on device", "drive is full")]
    [InlineData("Failed to initialize EGL", "Software")]
    [InlineData("qcow2: Could not open 'userdata'", "damaged")]
    public void EngineOutputBecomesAdvice(string log, string advice) =>
        Assert.Contains(advice, EmulatorSession.Suggest(log));

    [Fact]
    public void UnknownEngineOutputGivesNoAdvice() => Assert.Null(EmulatorSession.Suggest("all good"));
}

public class AvdWriterTests
{
    [Fact]
    public void ConfigCarriesTheVirtualHardware()
    {
        var hardware = new VirtualHardware(4, 3072, 720, 1280, 320, PerformanceProfile.Balanced);
        var text = AvdWriter.BuildConfig(Fakes.Instance(i => i.StorageGb = 16), Fakes.Image(), hardware);
        foreach (var expected in new[]
                 {
                     "hw.ramSize=3072", "hw.cpu.ncore=4", "hw.lcd.width=720", "hw.lcd.height=1280", "hw.lcd.density=320",
                     "disk.dataPartition.size=16G", "PlayStore.enabled=false", "hw.camera.back=none", "hw.audioInput=no",
                     "hw.audioOutput=yes", "abi.type=x86_64", @"image.sysdir.1=system-images\android-36\default\x86_64\",
                 })
            Assert.Contains(expected + "\r\n", text);
    }

    [Fact]
    public void PrivacySensitiveDevicesAreOffUnlessChosen()
    {
        var hardware = new VirtualHardware(2, 2048, 540, 960, 240, PerformanceProfile.Low);
        var defaults = AvdWriter.BuildConfig(Fakes.Instance(), Fakes.Image(), hardware);
        Assert.Contains("hw.audioInput=no", defaults);
        Assert.Contains("hw.camera.back=none", defaults);
        Assert.Contains("hw.camera.front=none", defaults);

        var chosen = AvdWriter.BuildConfig(Fakes.Instance(i => { i.Microphone = true; i.Camera = CameraMode.Webcam; }), Fakes.Image(), hardware);
        Assert.Contains("hw.audioInput=yes", chosen);
        Assert.Contains("hw.camera.back=webcam0", chosen);
        Assert.Contains("hw.camera.back=emulated", AvdWriter.BuildConfig(Fakes.Instance(i => i.Camera = CameraMode.Emulated), Fakes.Image(), hardware));
    }

    [Fact]
    public void PlayImagesAreMarkedAndNamesCannotBreakTheFile()
    {
        var hardware = new VirtualHardware(2, 2048, 540, 960, 240, PerformanceProfile.Low);
        var text = AvdWriter.BuildConfig(Fakes.Instance(i => i.Name = "Mine=\r\nhw.ramSize=1"), Fakes.Image("google_apis_playstore"), hardware);
        Assert.Contains("PlayStore.enabled=true", text);
        Assert.Equal(1, text.Split("hw.ramSize=").Length - 1);
    }

    [Fact]
    public void WritingNeverTouchesUserData()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        var avd = layout.AvdDir("nova1");
        Directory.CreateDirectory(avd);
        File.WriteAllText(Path.Combine(avd, "userdata-qemu.img"), "precious");

        AvdWriter.Write(layout, Fakes.Instance(), Fakes.Image(), new VirtualHardware(2, 2048, 540, 960, 240, PerformanceProfile.Low));

        Assert.Equal("precious", File.ReadAllText(Path.Combine(avd, "userdata-qemu.img")));
        Assert.Contains($"path={avd}", File.ReadAllText(layout.AvdIni("nova1")));   // always where the folder is now
        Assert.True(File.Exists(Path.Combine(avd, "config.ini")));
    }
}

public class InstanceManagerTests
{
    private static InstanceManager Manager(TempFolder temp, out Paths.PortableLayout layout)
    {
        layout = temp.Layout();
        layout.EnsureDirectories();
        return new InstanceManager(layout, new ConfigStore(layout));
    }

    private static void GiveData(Paths.PortableLayout layout, InstanceConfig instance, string content)
    {
        Directory.CreateDirectory(layout.AvdDir(instance.Id));
        File.WriteAllText(Path.Combine(layout.AvdDir(instance.Id), "userdata-qemu.img"), content);
    }

    [Theory]
    [InlineData("nova1", true)]
    [InlineData("my-phone_2", true)]
    [InlineData("", false)]
    [InlineData("../evil", false)]
    [InlineData("a b", false)]
    [InlineData("nova1;calc", false)]
    [InlineData("a\\b", false)]
    public void IdsAreSafeAsFolderNamesAndArguments(string id, bool valid) =>
        Assert.Equal(valid, InstanceManager.IsValidId(id));

    [Fact]
    public void CreatingNumbersInstancesAndPersistsThem()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        var first = manager.Create("  Phone  ", "img");
        var second = manager.Create("", "img", 16);
        Assert.Equal(("nova1", "Phone", 8), (first.Id, first.Name, first.StorageGb));
        Assert.Equal(("nova2", "Android", 16), (second.Id, second.Name, second.StorageGb));

        var reloaded = new InstanceManager(layout, new ConfigStore(layout));
        Assert.Equal(["nova1", "nova2"], reloaded.Instances.Select(i => i.Id));
    }

    [Fact]
    public void LeftoverFoldersAreNotReused()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        Directory.CreateDirectory(layout.AvdDir("nova1"));
        Assert.Equal("nova2", manager.Create("x", "img").Id);
    }

    [Fact]
    public void DeletingRemovesTheDataAndTheEntry()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        var instance = manager.Create("x", "img");
        GiveData(layout, instance, "data");
        File.WriteAllText(layout.AvdIni(instance.Id), "ini");

        manager.Delete(instance);
        Assert.False(Directory.Exists(layout.AvdDir(instance.Id)));
        Assert.False(File.Exists(layout.AvdIni(instance.Id)));
        Assert.Empty(manager.Instances);
        Assert.Throws<NovaDroidException>(() => manager.Delete(new InstanceConfig { Id = "../elsewhere" }));
    }

    [Fact]
    public async Task BackupAndRestoreBringBackTheOldData()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        var instance = manager.Create("x", "img");
        GiveData(layout, instance, "version one");
        File.WriteAllText(Path.Combine(layout.AvdDir(instance.Id), "x.lock"), "lock files stay out");

        var backup = await manager.BackupAsync(instance);
        Assert.EndsWith(".novabackup", backup);
        Assert.False(File.Exists(backup + ".part"));
        using (var zip = ZipFile.OpenRead(backup))
            Assert.DoesNotContain(zip.Entries, e => e.FullName.Contains(".lock"));

        GiveData(layout, instance, "version two");
        await manager.RestoreAsync(instance, backup);

        Assert.Equal("version one", File.ReadAllText(Path.Combine(layout.AvdDir(instance.Id), "userdata-qemu.img")));
        Assert.False(Directory.Exists(layout.AvdDir(instance.Id) + ".previous"));
        Assert.False(File.Exists(Path.Combine(layout.AvdDir(instance.Id), "novadroid-backup.txt")));
    }

    [Fact]
    public async Task ABackupFromAnotherImageLeavesCurrentDataAlone()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        var original = manager.Create("x", "image-a");
        GiveData(layout, original, "backed up");
        var backup = await manager.BackupAsync(original);

        var other = manager.Create("y", "image-b");
        GiveData(layout, other, "current");
        var error = await Assert.ThrowsAsync<NovaDroidException>(() => manager.RestoreAsync(other, backup));
        Assert.Contains("different Android image", error.Message);
        Assert.Equal("current", File.ReadAllText(Path.Combine(layout.AvdDir(other.Id), "userdata-qemu.img")));
    }

    [Fact]
    public async Task OtherZipFilesAreNotBackups()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        var instance = manager.Create("x", "img");
        GiveData(layout, instance, "current");
        var impostor = temp.Combine("impostor.novabackup");
        File.WriteAllBytes(impostor, Fakes.Zip(("userdata-qemu.img", [1, 2, 3])));

        await Assert.ThrowsAsync<NovaDroidException>(() => manager.RestoreAsync(instance, impostor));
        Assert.Equal("current", File.ReadAllText(Path.Combine(layout.AvdDir(instance.Id), "userdata-qemu.img")));
    }

    [Fact]
    public async Task BackupNeedsDataAndAStoppedInstance()
    {
        using var temp = new TempFolder();
        var manager = Manager(temp, out var layout);
        var instance = manager.Create("x", "img");
        await Assert.ThrowsAsync<NovaDroidException>(() => manager.BackupAsync(instance));

        GiveData(layout, instance, "data");
        using var inUse = new FileStream(Path.Combine(layout.AvdDir(instance.Id), "userdata-qemu.img.qcow2"),
            FileMode.Create, FileAccess.ReadWrite, FileShare.None);
        var error = await Assert.ThrowsAsync<NovaDroidException>(() => manager.BackupAsync(instance));
        Assert.Contains("Stop this instance", error.Message);
    }
}

public class ProcessTests
{
    [Fact]
    public void EnvironmentIsRedirectedIntoThePortableFolder()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        var start = new ProcessStartInfo("cmd.exe");
        start.Environment["ANDROID_SERIAL"] = "someone-elses-phone";

        PortableEnvironment.Apply(start, layout, 15037);
        var env = start.Environment;

        Assert.Equal(layout.AndroidDir, env["ANDROID_SDK_ROOT"]);
        Assert.Equal(layout.AvdHome, env["ANDROID_AVD_HOME"]);
        Assert.Equal("15037", env["ANDROID_ADB_SERVER_PORT"]);
        Assert.StartsWith(layout.Root, env["TEMP"]);
        Assert.StartsWith(layout.Root, env["LOCALAPPDATA"]);
        Assert.StartsWith(layout.Root, env["USERPROFILE"]);
        Assert.False(env.ContainsKey("ANDROID_SERIAL"));
        Assert.True(Directory.Exists(layout.EngineTempDir));
    }

    [Fact]
    public void FreePortsCanBeBoundAndSkipBusyOnes()
    {
        var port = PortableEnvironment.FindFreePort(25000, step: 2, width: 2);
        Assert.InRange(port, 25000, 27000);
        foreach (var p in new[] { port, port + 1 })
        {
            using var socket = new TcpListener(IPAddress.Loopback, p);
            socket.Start();
        }

        var busy = new TcpListener(IPAddress.Loopback, port);
        busy.Start();
        try
        {
            Assert.NotEqual(port, PortableEnvironment.FindFreePort(port));
            Assert.Contains(port, PortableEnvironment.PortsInUse());
        }
        finally
        {
            busy.Stop();
        }
    }

    [Fact]
    public void ClosingTheJobEndsItsProcesses()
    {
        var child = Process.Start(new ProcessStartInfo("ping.exe", "-n 120 127.0.0.1")
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
        })!;
        try
        {
            var job = new ProcessJob();
            job.Add(child);
            Assert.True(job.Contains(child));
            Assert.False(child.HasExited);

            job.Dispose();
            Assert.True(child.WaitForExit(10_000), "the process outlived its job");
        }
        finally
        {
            if (!child.HasExited) child.Kill();
            child.Dispose();
        }
    }
}
