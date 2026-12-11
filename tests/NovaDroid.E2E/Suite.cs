using System.Diagnostics;
using System.Text;
using NovaDroid.Core;
using NovaDroid.Core.Config;
using NovaDroid.Core.Control;
using NovaDroid.Core.Diagnostics;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Input;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;

namespace NovaDroid.E2E;

/// <summary>Each step asserts an observable effect inside Android or on the host.</summary>
internal sealed class Suite(PortableLayout layout, ConfigStore store, string imageId, string testApk, HashSet<string>? only)
{
    private const string Package = "com.novadroid.testapp";
    private readonly List<(string Name, string Result, string Detail)> _results = [];
    private AdbServer _adbServer = null!;
    private InstanceManager _manager = null!;
    private InstanceConfig _instance = null!;
    private SystemImage _image = null!;
    private HostInfo _host = null!;
    private VirtualHardware _hardware = null!;
    private EmulatorSession? _session;
    private PortableLayout _layout = layout;

    private AdbClient Adb => _session!.Adb ?? throw new InvalidOperationException("Android is not running");
    private AppManager Apps => new(_layout, Adb, new DeviceProfile(_image.ApiLevel, _image.Abis));

    public async Task<int> DebugAsync(string[] commands)
    {
        _host = HostInfo.Detect(_layout.Root);
        _image = SystemImage.Scan(_layout).First(i => i.Id == imageId);
        _manager = new InstanceManager(_layout, store);
        _instance = _manager.Instances.First(i => i.ImageId == imageId);
        _hardware = PerformancePlanner.Plan(_instance, _host);
        using var adbServer = new AdbServer(_layout);
        _adbServer = adbServer;
        await StartSession();
        File.Copy(_layout.HelperJar, Path.Combine(_layout.TempDir, "debug-helper.jar"), true);
        await Adb.RunAsync(["push", _layout.HelperJar, "/data/local/tmp/nova-helper.jar"]);
        foreach (var command in commands)
        {
            var result = await Adb.ShellAsync(command, TimeSpan.FromSeconds(90));
            Console.WriteLine($"$ {command}\n{string.Join('\n', result.Combined.Split('\n').Select(l => l.Length > 220 ? l[..220] : l).Take(60))}");
        }

        await _session!.DisposeAsync();
        return 0;
    }

    public async Task<int> RunAsync()
    {
        _host = HostInfo.Detect(_layout.Root);
        Console.WriteLine($"host: {_host.CpuName}, {_host.LogicalProcessors} threads, {_host.TotalRamMb} MB, GPU {string.Join("/", _host.Gpus)}, {_host.WindowsVersion}, {_host.Virtualization}, battery={_host.OnBattery}");
        _image = SystemImage.Scan(_layout).First(i => i.Id == imageId);
        Console.WriteLine($"image: {_image.DisplayName}, api {_image.ApiLevel}, abis {string.Join(",", _image.Abis)}");
        _manager = new InstanceManager(_layout, store);
        _instance = _manager.Instances.FirstOrDefault(i => i.ImageId == imageId) ?? _manager.Create("E2E " + _image.Flavor, imageId);
        _hardware = PerformancePlanner.Plan(_instance, _host);
        _adbServer = new AdbServer(_layout);

        try
        {
            await Step("boot", Boot);
            if (_session?.State == EmulatorState.Running)
            {
                await Step("frames", Frames);
                await Step("network", Network);
                await Step("apk-invalid", InvalidApk);
                await Step("apk-install", InstallApk);
                await Step("apk-list", ListApps);
                await Step("apk-launch", LaunchApk);
                await Step("touch", Touch);
                await Step("multitouch", MultiTouch);
                await Step("wheel", Wheel);
                await Step("keyboard", Keyboard);
                await Step("navigation", Navigation);
                await Step("clipboard", Clipboard);
                await Step("app-internet", AppInternet);
                await Step("audio", Audio);
                await Step("rotation", Rotation);
                await Step("screenshot", Screenshot);
                await Step("files", Files);
                await Step("storage", Storage);
                await Step("persistence", Persistence);
                await Step("crash-recovery", CrashRecovery);
                await Step("resolution", Resolution);
                await Step("move-folder", MoveFolder);
                await Step("backup-restore", BackupRestore);
                await Step("apk-uninstall", Uninstall);
                await Step("shutdown", Shutdown);
            }
        }
        finally
        {
            if (_session is not null) await _session.DisposeAsync();
            _adbServer.Dispose();
        }

        WriteReport();
        return _results.Any(r => r.Result == "FAIL") ? 1 : 0;
    }

    private async Task Step(string name, Func<Task<string>> action)
    {
        if (only is not null && name is not ("boot" or "shutdown") && !only.Contains(name)) return;
        var watch = Stopwatch.StartNew();
        try
        {
            var detail = await action();
            _results.Add((name, "PASS", detail));
            Console.WriteLine($"PASS {name} ({watch.Elapsed.TotalSeconds:0.0}s): {detail}");
        }
        catch (Exception ex)
        {
            var message = ex is NovaDroidException n ? n.FullMessage : ex.Message;
            _results.Add((name, "FAIL", message));
            Console.WriteLine($"FAIL {name} ({watch.Elapsed.TotalSeconds:0.0}s): {message}");
            if (ex is not (InvalidOperationException or NovaDroidException)) Console.WriteLine(ex);
        }
    }

    private static void Require(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    // ---- session ----

    private async Task StartSession()
    {
        _session = new EmulatorSession(_layout, _adbServer, _instance, _image, _hardware);
        _session.Notice += n => Console.WriteLine($"    notice: {n}");
        await _session.StartAsync();
        _manager.Save();
    }

    private async Task Restart()
    {
        await _session!.StopAsync();
        await StartSession();
    }

    private async Task<string> Boot()
    {
        await StartSession();
        return $"{_session!.BootDuration!.Value.TotalSeconds:0}s, virtual Wi-Fi={_session.UsingWifi}, hardware graphics={_session.UsingHardwareGraphics} ({_session.GraphicsDescription}), {_hardware.CpuCores} cores {_hardware.RamMb} MB {_hardware.Width}x{_hardware.Height}";
    }

    // ---- logcat helpers for the test app ----

    private Task ClearLog() => Adb.RunAsync(["logcat", "-c"]);

    private async Task<string> TestLog()
    {
        var result = await Adb.RunAsync(["logcat", "-d", "-s", "NOVATEST:I", "-v", "raw"]);
        return result.Output.Replace("\r", "");
    }

    private async Task<string> WaitForLog(string text, int seconds = 20)
    {
        var watch = Stopwatch.StartNew();
        string log;
        do
        {
            log = await TestLog();
            if (log.Contains(text)) return log;
            await Task.Delay(500);
        } while (watch.Elapsed.TotalSeconds < seconds);

        throw new InvalidOperationException($"'{text}' never appeared. Last lines: {string.Join(" | ", log.Split('\n').TakeLast(6))}");
    }

    private async Task Command(string command)
    {
        var result = await Adb.ShellAsync($"am start -n {Package}/.MainActivity --es cmd {AdbClient.Quote(command)}");
        Require(!result.Combined.Contains("Error:"), result.Combined);
    }

    private async Task EnsureForeground()
    {
        await Adb.ShellAsync($"am start -n {Package}/.MainActivity");
        await Task.Delay(1500);
    }

    // ---- steps ----

    private async Task<string> Frames()
    {
        using var frames = new FrameStream(_session!.Control!, Path.Combine(_layout.EngineTempDir, "e2e-frame.raw"));
        var size = "";
        long lit = 0;
        frames.Start(_hardware.Width, _hardware.Height, f =>
        {
            size = $"{f.Width}x{f.Height}";
            unsafe
            {
                var p = (byte*)f.Pixels;
                long count = 0;
                for (long i = 0; i < (long)f.Width * f.Height * 4; i += 4096)
                    if (p[i] + p[i + 1] + p[i + 2] > 30) count++;
                lit = Math.Max(lit, count);
            }
        });
        await Task.Delay(1500);
        var before = frames.FramesReceived;
        var watch = Stopwatch.StartNew();
        // Keep the screen moving with continuous swipes to measure delivered frame rate.
        var middle = _hardware.Width / 2;
        while (watch.Elapsed.TotalSeconds < 8)
        {
            for (var step = 0; step <= 20; step++)
            {
                _session.Control!.Touch(new TouchPoint(0, middle, _hardware.Height * 3 / 4 - step * _hardware.Height / 40, true));
                await Task.Delay(16);
            }

            _session.Control!.Touch(new TouchPoint(0, middle, _hardware.Height / 4, false));
            await Task.Delay(120);
            _session.Control!.KeyPress("GoHome");
            await Task.Delay(300);
        }

        var fps = (frames.FramesReceived - before) / watch.Elapsed.TotalSeconds;
        Require(frames.FramesReceived > 5 && lit > 0, $"frames={frames.FramesReceived} lit={lit} error={frames.LastError}");
        return $"{size}, {frames.FramesReceived} frames, {fps:0} frames/s while swiping";
    }

    private async Task<string> Network()
    {
        var host = await NetworkDiagnostics.HostAsync();
        // Mobile data connects a little after boot.
        var watch = Stopwatch.StartNew();
        while (!await NetworkDiagnostics.IsValidatedAsync(Adb) && watch.Elapsed.TotalSeconds < 90) await Task.Delay(3000);
        var guest = await NetworkDiagnostics.GuestAsync(Adb, Apps);
        var text = string.Join("; ", host.Concat(guest).Select(c => $"{c.Name}={c.State} [{c.Detail}]"));
        Require(guest.All(c => c.State == CheckState.Pass), text);
        return text;
    }

    private async Task<string> InvalidApk()
    {
        var bad = Path.Combine(_layout.TempDir, "not-an-app.apk");
        await File.WriteAllTextAsync(bad, "this is not a zip file");
        var result = await Apps.InstallAsync([bad]);
        Require(!result.Success && result.Title.Contains("not a valid APK"), $"unexpected: {result}");
        return result.Title;
    }

    private async Task<string> InstallApk()
    {
        var result = await Apps.InstallAsync([testApk]);
        Require(result.Success, $"{result.Title}: {result.Detail}");
        return $"{result.PackageName} installed";
    }

    private async Task<string> ListApps()
    {
        var apps = await Apps.ListAsync();
        var test = apps.FirstOrDefault(a => a.Package == Package);
        Require(test is not null, "test app not in the list");
        Require(test!.Label == "Nova Test" && test.Icon.Length > 100, $"label='{test.Label}' icon={test.Icon.Length} chars");
        return $"{apps.Count} launchable apps; label and icon read for {test.Label} {test.Version}";
    }

    private async Task<string> LaunchApk()
    {
        await ClearLog();
        var app = (await Apps.ListAsync()).First(a => a.Package == Package);
        await Apps.LaunchAsync(app);
        await WaitForLog("created launches=");
        Require(await Apps.IsRunningAsync(Package), "process not running");
        await Task.Delay(2000);
        return "activity created and process running";
    }

    private async Task<string> Touch()
    {
        await EnsureForeground();
        await ClearLog();
        int x = _hardware.Width / 2, y = _hardware.Height * 3 / 5;
        _session!.Control!.Touch(new TouchPoint(0, x, y, true));
        await Task.Delay(120);
        _session.Control.Touch(new TouchPoint(0, x, y, false));
        await WaitForLog("action=ACTION_UP");

        _session.Control.Touch(new TouchPoint(0, x, y, true));
        for (var i = 1; i <= 8; i++)
        {
            await Task.Delay(30);
            _session.Control.Touch(new TouchPoint(0, x + i * 10, y, true));
        }

        _session.Control.Touch(new TouchPoint(0, x + 80, y, false));
        var log = await WaitForLog($"={x + 80},{y}");
        Require(log.Contains($"ACTION_DOWN pointers=1 p0={x},{y}"), "tap did not land where it was aimed: " + log);
        Require(log.Contains("ACTION_MOVE"), "drag produced no move events");
        return $"tap and drag arrived at the exact coordinates ({x},{y})";
    }

    private async Task<string> MultiTouch()
    {
        await EnsureForeground();
        await ClearLog();
        int y = _hardware.Height * 3 / 5, a = _hardware.Width / 4, b = _hardware.Width * 3 / 4;
        _session!.Control!.Touch(new TouchPoint(0, a, y, true));
        await Task.Delay(80);
        _session.Control.Touch(new TouchPoint(1, b, y, true));
        await Task.Delay(120);
        _session.Control.Touch(new TouchPoint(1, b, y, false));
        _session.Control.Touch(new TouchPoint(0, a, y, false));
        await WaitForLog("pointers=2");
        await Task.Delay(300);
        return "two simultaneous touch points reached the app";
    }

    private async Task<string> Keyboard()
    {
        await EnsureForeground();
        await Command("focus");
        await Task.Delay(1000);
        await ClearLog();
        foreach (var c in "Hello Nova 123!")
        {
            _session!.Control!.Text(c.ToString());
            await Task.Delay(40);
        }

        await WaitForLog("text=Hello Nova 123!");
        _session!.Control!.KeyPress("Backspace");
        var log = await WaitForLog("key=KEYCODE_DEL");
        await Task.Delay(500);
        log = await TestLog();
        Require(log.Contains("text=Hello Nova 123\n"), "Backspace did not delete: " + log.Split('\n').TakeLast(4).Aggregate((p, q) => p + " | " + q));
        return "typed text including capitals, digits and punctuation; Backspace deletes";
    }

    private async Task<string> Navigation()
    {
        await EnsureForeground();
        async Task<string> Focus()
        {
            var result = await Adb.ShellAsync("dumpsys window | grep -m1 mCurrentFocus");
            return result.Output.Trim();
        }

        _session!.Control!.KeyPress("GoHome");
        await Task.Delay(2500);
        var home = await Focus();
        Require(!home.Contains(Package), "Home did not leave the app: " + home);
        // Recents is drawn inside the launcher's window, so it is checked from within the app.
        await EnsureForeground();
        _session.Control.KeyPress("AppSwitch");
        await Task.Delay(3000);
        var recents = await Focus();
        Require(!recents.Contains(Package), "Recents did not leave the app: " + recents);
        await EnsureForeground();
        // The first Back may only dismiss the keyboard.
        _session.Control.KeyPress("GoBack");
        await Task.Delay(1000);
        _session.Control.KeyPress("GoBack");
        await Task.Delay(2500);
        var back = await Focus();
        Require(!back.Contains(Package), "Back did not leave the app: " + back);
        return "Home, Recents and Back work";
    }

    private async Task<string> Wheel()
    {
        await EnsureForeground();
        await ClearLog();
        // The engine's wheel event never reaches apps, so the wheel is a drag; check Android sees one.
        int x = _hardware.Width / 2, y = _hardware.Height * 3 / 5;
        var gesture = new ScrollGesture(0, point => _session!.Control!.Touch(point));
        gesture.Scroll(x, y, 0, -1, _hardware.Width, _hardware.Height);
        gesture.Scroll(x, y, 0, -1, _hardware.Width, _hardware.Height);
        await Task.Delay(200);
        gesture.End();
        await Task.Delay(1500);
        var touches = (await TestLog()).Split('\n').Select(l => l.Trim()).Where(l => l.StartsWith("touch")).ToList();
        var moves = touches.Count(l => l.Contains("ACTION_MOVE"));
        Require(touches.Count > 0 && touches[0].Contains("ACTION_DOWN"), "the drag did not start");
        Require(moves > 0, "the app saw no movement");
        Require(touches[^1].Contains("ACTION_UP"), "the drag was not released: " + touches[^1]);
        return $"two notches arrived as one drag with {moves} moves, ending: {touches[^1]}";
    }

    private async Task<string> Clipboard()
    {
        var text = "nova-clipboard-" + Environment.TickCount64;
        await _session!.Control!.SetClipboardAsync(text);
        await Task.Delay(800);
        var read = await _session.Control.GetClipboardAsync();
        Require(read == text, $"read back '{read}'");
        await EnsureForeground();
        await Command("focus");
        await Task.Delay(800);
        await Adb.ShellAsync("input keyevent KEYCODE_MOVE_END");
        await Adb.ShellAsync("input keycombination KEYCODE_CTRL_LEFT KEYCODE_A");
        await ClearLog();
        _session.Control.Key("Control", true);
        _session.Control.KeyPress("v");
        _session.Control.Key("Control", false);
        await WaitForLog("text=" + text);
        return "host text set on Android clipboard and pasted with Ctrl+V";
    }

    private async Task<string> AppInternet()
    {
        await ClearLog();
        await Command("net");
        await WaitForLog("net code=204", 45);
        return "the installed app completed an HTTPS request (204)";
    }

    private async Task<string> Audio()
    {
        await ClearLog();
        var process = _session!.EngineProcess ?? throw new InvalidOperationException("engine process unknown");
        await Command("tone");
        var peak = 0f;
        var seen = false;
        var watch = Stopwatch.StartNew();
        while (watch.Elapsed.TotalSeconds < 12)
        {
            var state = AudioSessions.Read(process.Id);
            if (state is not null)
            {
                seen = true;
                peak = Math.Max(peak, state.Peak);
            }

            if (peak > 0.01f && watch.Elapsed.TotalSeconds > 2) break;
            await Task.Delay(100);
        }

        var log = await WaitForLog("tone head=", 20);
        Require(seen, "the engine has no Windows audio session");
        Require(peak > 0.001f, $"audio session peak stayed at {peak}");
        var muted = AudioSessions.SetMute(process.Id, true) && AudioSessions.Read(process.Id)!.Muted;
        AudioSessions.SetMute(process.Id, false);
        Require(muted, "mute did not apply");
        return $"tone reached Windows audio (peak {peak:0.000}); per-app mute works";
    }

    private async Task<string> Rotation()
    {
        await EnsureForeground();
        await Adb.ShellAsync("settings put system accelerometer_rotation 1");
        await ClearLog();
        var sizes = new List<string>();
        using var frames = new FrameStream(_session!.Control!, Path.Combine(_layout.EngineTempDir, "e2e-rotate.raw"));
        frames.Start(_hardware.Width, _hardware.Height, f =>
        {
            var size = $"{f.Width}x{f.Height}@{f.Rotation}";
            lock (sizes) if (sizes.LastOrDefault() != size) sizes.Add(size);
        });
        // The screen is landscape by default, so a quarter turn may go either way.
        var (start, turned) = _hardware.Width > _hardware.Height ? ("landscape", "portrait") : ("portrait", "landscape");
        await _session.Control!.SetRotationAsync(1);
        await WaitForLog($"config orientation={turned}", 25);
        await Task.Delay(3000);

        // Record how touch coordinates map while rotated.
        await ClearLog();
        _session.Control.Touch(new TouchPoint(0, 200, 600, true));
        await Task.Delay(150);
        _session.Control.Touch(new TouchPoint(0, 200, 600, false));
        await Task.Delay(800);
        var touch = (await TestLog()).Split('\n').FirstOrDefault(l => l.Contains("ACTION_DOWN")) ?? "(no touch seen)";

        await ClearLog();
        await _session.Control.SetRotationAsync(0);
        await WaitForLog($"config orientation={start}", 25);
        string seen;
        lock (sizes) seen = string.Join(" ", sizes);
        return $"app saw {turned} then {start}; frames {seen}; sent (200,600) while turned, app got: {touch}";
    }

    private async Task<string> Screenshot()
    {
        var png = await _session!.Control!.ScreenshotPngAsync();
        Require(png.Length > 1000 && png[1] == 'P' && png[2] == 'N' && png[3] == 'G', "not a PNG");
        var file = Path.Combine(_layout.ScreenshotsDir, "e2e.png");
        await File.WriteAllBytesAsync(file, png);
        return $"{png.Length / 1024} KB PNG";
    }

    private async Task<string> Files()
    {
        var sharing = new FileSharing(Adb);
        var name = "nova share test (1).txt";
        var source = Path.Combine(_layout.SharedDir, name);
        var content = "hello from windows " + Guid.NewGuid();
        await File.WriteAllTextAsync(source, content);
        await sharing.SendAsync([source]);
        var listing = await sharing.ListAsync(FileSharing.DefaultFolder);
        var entry = listing.FirstOrDefault(e => e.Name == name);
        Require(entry is not null && entry.Size == content.Length, "file missing in Android listing: " + string.Join(",", listing.Select(e => e.Name)));
        var target = Path.Combine(_layout.TempDir, "pulled");
        await sharing.ReceiveAsync(entry!.Path, target);
        Require(await File.ReadAllTextAsync(Path.Combine(target, name)) == content, "content differs after round trip");
        return "file sent to Android, listed, and copied back unchanged";
    }

    private async Task<string> Storage()
    {
        var report = await Apps.StorageAsync();
        Require(report is not null && report.TotalBytes > 1_000_000_000, "no storage figures");
        var sized = (await Apps.ListAsync()).Count(a => a.TotalBytes > 0);
        Require(sized > 0, "no per-app sizes");
        return $"{report!.UsedBytes / 1e9:0.00} of {report.TotalBytes / 1e9:0.00} GB used, sizes for {sized} apps";
    }

    private async Task<string> Persistence()
    {
        await EnsureForeground();
        await ClearLog();
        await Command("write:kept-across-restart");
        await WaitForLog("written=kept-across-restart");
        await Task.Delay(3000);
        await Restart();
        await ClearLog();
        await Command("read");
        await WaitForLog("value=kept-across-restart", 60);
        return $"app data survived a full stop and start (second boot {_session!.BootDuration!.Value.TotalSeconds:0}s)";
    }

    private async Task<string> CrashRecovery()
    {
        await Task.Delay(3000);
        await Adb.ShellAsync("sync");
        var reports = Directory.GetFiles(_layout.CrashDir).Length;
        var engine = _session!.EngineProcess!;
        engine.Kill();
        var watch = Stopwatch.StartNew();
        while (_session.State == EmulatorState.Running && watch.Elapsed.TotalSeconds < 20) await Task.Delay(200);
        Require(_session.State == EmulatorState.Failed, $"state after killing the engine: {_session.State}");
        Require(Directory.GetFiles(_layout.CrashDir).Length > reports, "no crash report written");
        await StartSession();
        await ClearLog();
        await Command("read");
        await WaitForLog("value=kept-across-restart", 60);
        return "engine killed: failure reported, crash report saved, restart succeeded with data intact";
    }

    private async Task<string> Resolution()
    {
        await _session!.StopAsync();
        _instance.Width = 1080;
        _instance.Height = 1920;
        _instance.Density = 420;
        _hardware = PerformancePlanner.Plan(_instance, _host);
        await StartSession();
        var size = (await Adb.ShellAsync("wm size; wm density")).Output.Replace("\r", "").Trim().Replace("\n", ", ");
        Require(size.Contains("1080x1920") && size.Contains("420"), size);
        return size;
    }

    private async Task<string> MoveFolder()
    {
        await _session!.StopAsync();
        await _session.DisposeAsync();
        _session = null;
        _adbServer.Dispose();
        await Task.Delay(3000);
        var newRoot = _layout.Root + " moved";
        if (Directory.Exists(newRoot)) throw new InvalidOperationException($"{newRoot} already exists");
        var oldRoot = _layout.Root;
        Directory.Move(oldRoot, newRoot);
        try
        {
            _layout = new PortableLayout(newRoot);
            NovaDroid.Core.Logging.Log.Initialize(_layout.LogsDir);
            _manager = new InstanceManager(_layout, new ConfigStore(_layout));
            _instance = _manager.Find(_instance.Id)!;
            _instance.Width = _instance.Height = _instance.Density = null;
            _hardware = PerformancePlanner.Plan(_instance, _host);
            _adbServer = new AdbServer(_layout);
            await StartSession();
            await ClearLog();
            await Command("read");
            await WaitForLog("value=kept-across-restart", 60);
            return "folder renamed while stopped; Android booted from the new path with data intact";
        }
        finally
        {
            if (_session is not null)
            {
                await _session.StopAsync();
                await _session.DisposeAsync();
                _session = null;
            }

            _adbServer.Dispose();
            await Task.Delay(3000);
            Directory.Move(_layout.Root, oldRoot);
            _layout = new PortableLayout(oldRoot);
            NovaDroid.Core.Logging.Log.Initialize(_layout.LogsDir);
            _manager = new InstanceManager(_layout, new ConfigStore(_layout));
            _instance = _manager.Find(_instance.Id)!;
            _adbServer = new AdbServer(_layout);
        }
    }

    private async Task<string> BackupRestore()
    {
        if (_session is not null)
        {
            await _session.StopAsync();
        }

        var backup = await _manager.BackupAsync(_instance);
        await StartSession();
        await ClearLog();
        await Command("write:changed-after-backup");
        await WaitForLog("written=changed-after-backup", 60);
        await Task.Delay(3000);
        await _session!.StopAsync();
        await _manager.RestoreAsync(_instance, backup);
        await StartSession();
        await ClearLog();
        await Command("read");
        await WaitForLog("value=kept-across-restart", 60);
        var size = new FileInfo(backup).Length;
        File.Delete(backup);
        return $"backup ({size / 1e9:0.00} GB) restored the earlier app data";
    }

    private async Task<string> Uninstall()
    {
        if (_session?.State != EmulatorState.Running) await StartSession();
        await Apps.UninstallAsync(Package);
        Require((await Apps.ListAsync()).All(a => a.Package != Package), "still listed");
        return "removed and no longer listed";
    }

    private async Task<string> Shutdown()
    {
        if (_session?.State != EmulatorState.Running) await StartSession();
        var engine = _session!.EngineProcess!.Id;
        var watch = Stopwatch.StartNew();
        await _session.StopAsync();
        var seconds = watch.Elapsed.TotalSeconds;
        _adbServer.Dispose();
        await Task.Delay(2000);
        var left = Process.GetProcesses()
            .Where(p => p.ProcessName.StartsWith("qemu-system") || p.ProcessName is "emulator" or "netsimd" or "adb")
            .Where(p =>
            {
                try { return p.MainModule?.FileName.StartsWith(_layout.Root, StringComparison.OrdinalIgnoreCase) == true; }
                catch (Exception) { return false; }
            })
            .Select(p => p.ProcessName).ToList();
        Require(left.Count == 0, "processes left running: " + string.Join(", ", left));
        _adbServer = new AdbServer(_layout);
        return $"clean power-off in {seconds:0}s; no engine, helper or adb process left";
    }

    private void WriteReport()
    {
        var text = new StringBuilder();
        text.AppendLine($"# End-to-end run {DateTime.Now:yyyy-MM-dd HH:mm}");
        text.AppendLine($"Host: {_host.CpuName}, {_host.TotalRamMb} MB, {string.Join("/", _host.Gpus)}, {_host.WindowsVersion}, battery={_host.OnBattery}");
        text.AppendLine($"Image: {_image.Id}");
        text.AppendLine();
        text.AppendLine("| Check | Result | Detail |");
        text.AppendLine("|---|---|---|");
        foreach (var (name, result, detail) in _results)
            text.AppendLine($"| {name} | {result} | {detail.Replace("|", "\\|").Replace("\r", "").Replace("\n", " ")} |");
        File.WriteAllText(Path.Combine(_layout.DataDir, "e2e-results.md"), text.ToString());
        Console.WriteLine($"\n{_results.Count(r => r.Result == "PASS")} passed, {_results.Count(r => r.Result == "FAIL")} failed");
    }
}
