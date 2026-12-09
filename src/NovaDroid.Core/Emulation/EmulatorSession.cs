using System.ComponentModel;
using System.Diagnostics;
using System.Text;
using Grpc.Core;
using NovaDroid.Core.Config;
using NovaDroid.Core.Control;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Emulation;

/// <summary>
/// The life of one running Android instance: prepare, launch, follow the boot, watch for crashes,
/// and shut down cleanly.
/// </summary>
public sealed class EmulatorSession : IAsyncDisposable
{
    private static readonly TimeSpan BootTimeout = TimeSpan.FromMinutes(12);

    private readonly PortableLayout _layout;
    private readonly AdbServer _adbServer;
    private readonly SemaphoreSlim _lifecycle = new(1, 1);
    private readonly Queue<string> _logTail = new();
    private ProcessJob? _job;
    private Process? _launcher;
    private Process? _engine;
    private StreamWriter? _engineLog;
    private CancellationTokenSource? _bootCancellation;
    private volatile bool _stopRequested;
    private LaunchPorts? _ports;
    private string _controlToken = "";
    // Tokens from discovery files left behind by an earlier engine; the engine refuses them.
    private readonly HashSet<string> _rejectedTokens = [];

    public EmulatorSession(PortableLayout layout, AdbServer adbServer, InstanceConfig instance, SystemImage image, VirtualHardware hardware)
    {
        _layout = layout;
        _adbServer = adbServer;
        Instance = instance;
        Image = image;
        Hardware = hardware;
    }

    public InstanceConfig Instance { get; }
    public SystemImage Image { get; }
    public VirtualHardware Hardware { get; }
    public EmulatorState State { get; private set; } = EmulatorState.Stopped;
    public BootStage Stage { get; private set; } = BootStage.Preparing;
    public string? FailureMessage { get; private set; }
    public bool UsingWifi { get; private set; }
    public bool UsingHardwareGraphics { get; private set; }
    public bool Accelerated { get; private set; }
    public string? GraphicsDescription { get; private set; }
    public DateTimeOffset? StartedAt { get; private set; }
    public TimeSpan? BootDuration { get; private set; }
    public AdbClient? Adb { get; private set; }
    public EmulatorControl? Control { get; private set; }
    public string EngineLogFile => Path.Combine(_layout.LogsDir, $"engine-{Instance.Id}.log");

    /// <summary>Raised on a background thread whenever state, stage or a notice changes.</summary>
    public event Action<EmulatorSession>? Changed;
    public event Action<string>? Notice;

    public Process? EngineProcess => _engine is { HasExited: false } ? _engine : null;

    public async Task StartAsync(bool wipeData = false, CancellationToken ct = default)
    {
        await _lifecycle.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (State is EmulatorState.Starting or EmulatorState.Booting or EmulatorState.Running) return;
            _stopRequested = false;
            FailureMessage = null;
            BootDuration = null;
            _bootCancellation = CancellationTokenSource.CreateLinkedTokenSource(ct);
            SetState(EmulatorState.Starting, BootStage.Preparing);

            try
            {
                CheckPrerequisites();
                var attempts = EngineArguments.Attempts(Instance);
                for (var i = 0; ; i++)
                {
                    var (wifi, hardwareGraphics) = attempts[i];
                    try
                    {
                        await LaunchAndWaitAsync(wifi, hardwareGraphics, wipeData, _bootCancellation.Token).ConfigureAwait(false);
                        break;
                    }
                    catch (EngineExitedException ex) when (i + 1 < attempts.Count && !_stopRequested)
                    {
                        var next = attempts[i + 1];
                        var change = next.HardwareGraphics != hardwareGraphics
                            ? "Hardware graphics could not start on this PC. Retrying with software graphics (slower)."
                            : "Virtual Wi-Fi could not start on this PC. Retrying with Android's simulated mobile data connection.";
                        Log.Warn("engine", $"Engine stopped during boot (exit code 0x{ex.ExitCode:X8}, wifi={wifi}, hardwareGraphics={hardwareGraphics}). {change}");
                        Notice?.Invoke(change);
                        CleanUpProcesses();
                    }
                }

                // Only blame Wi-Fi once a start without it has actually booted.
                if (!UsingWifi && attempts[0].Wifi)
                {
                    Instance.WifiFailedOnMachine = Environment.MachineName;
                    Changed?.Invoke(this);
                }
            }
            catch (OperationCanceledException)
            {
                CleanUpProcesses();
                SetState(EmulatorState.Stopped, BootStage.Preparing);
                throw;
            }
            catch (Exception ex)
            {
                var failure = ex as NovaDroidException ?? new NovaDroidException(
                    ex is EngineExitedException exited
                        ? $"Android could not start: the engine stopped (exit code 0x{exited.ExitCode:X8})."
                        : $"Android could not start: {ex.Message}",
                    SuggestionFromLog(), ex);
                if (!_stopRequested) WriteCrashReport(failure.Message);
                CleanUpProcesses();
                if (_stopRequested)
                {
                    SetState(EmulatorState.Stopped, BootStage.Preparing);
                    return;
                }

                FailureMessage = failure.FullMessage;
                SetState(EmulatorState.Failed, Stage);
                Log.Error("engine", failure.Message, ex);
                throw failure;
            }
        }
        finally
        {
            _lifecycle.Release();
        }
    }

    private void CheckPrerequisites()
    {
        if (System.Runtime.InteropServices.RuntimeInformation.OSArchitecture != System.Runtime.InteropServices.Architecture.X64)
            throw new NovaDroidException("This processor architecture is not supported.",
                "Google's engine for Windows only exists for 64-bit Intel and AMD processors; Windows on ARM is not supported.");
        if (!File.Exists(_layout.EmulatorExe) || !File.Exists(_layout.AdbExe))
            throw new NovaDroidException("The Android engine is not installed in this folder.", "Run setup to download it.");
        if (!File.Exists(Path.Combine(_layout.AndroidDir, Image.SysDir, "system.img")))
            throw new NovaDroidException($"The system image for '{Instance.Name}' is missing.", "Run setup to download it again.");

        if (Instance.HardwareAcceleration)
        {
            var virtualization = HostInfo.DetectVirtualization();
            if (virtualization is VirtualizationState.FeatureDisabled or VirtualizationState.HypervisorNotRunning)
                throw new NovaDroidException(
                    "Hardware virtualization is not available.",
                    HostInfo.DescribeVirtualization(virtualization) +
                    "\n\nAlternatively turn off 'Hardware acceleration' in this instance's settings to use software emulation. It is many times slower and Android may take a very long time to start.");
        }

        var free = new DriveInfo(Path.GetPathRoot(_layout.Root)!).AvailableFreeSpace;
        if (free < 2L * 1024 * 1024 * 1024)
            throw new NovaDroidException($"Only {free / 1e9:0.0} GB is free on the drive.", "Android needs at least 2 GB of free space to start safely.");
    }

    private async Task LaunchAndWaitAsync(bool wifi, bool hardwareGraphics, bool wipeData, CancellationToken ct)
    {
        Stage = BootStage.Preparing;
        RemoveStaleLocks();
        AvdWriter.Write(_layout, Instance, Image, Hardware);
        await _adbServer.EnsureStartedAsync(ct).ConfigureAwait(false);

        // Ports above 5585 keep other tools' adb servers from picking this emulator up.
        var ports = new LaunchPorts(
            PortableEnvironment.FindFreePort(5700 , step: 2, width: 2),
            PortableEnvironment.FindFreePort(8700));
        _ports = ports;
        _rejectedTokens.Clear();
        // The ports were free, so any discovery file naming them belongs to an engine that is gone.
        RemoveDiscoveryFiles(ports);
        UsingWifi = wifi;
        UsingHardwareGraphics = hardwareGraphics;
        GraphicsDescription = null;
        Accelerated = Instance.HardwareAcceleration;
        var arguments = EngineArguments.Build(Instance, ports, wifi, hardwareGraphics, Accelerated, wipeData);

        var start = new ProcessStartInfo(_layout.EmulatorExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = _layout.EmulatorDir,
        };
        PortableEnvironment.Apply(start, _layout, _adbServer.Port);
        foreach (var argument in arguments) start.ArgumentList.Add(argument);

        SetState(EmulatorState.Starting, BootStage.LaunchingEngine);
        Log.Info("engine", $"Starting '{Instance.Name}': {string.Join(' ', arguments)}");
        OpenEngineLog(arguments);

        var stopwatch = Stopwatch.StartNew();
        _job = new ProcessJob();
        _launcher = new Process { StartInfo = start };
        _launcher.OutputDataReceived += (_, e) => OnEngineLine(e.Data);
        _launcher.ErrorDataReceived += (_, e) => OnEngineLine(e.Data);
        if (!_launcher.Start()) throw new NovaDroidException("The engine could not be started.");
        _job.Add(_launcher);
        ProcessJob.DisablePowerThrottling(_launcher);
        _launcher.BeginOutputReadLine();
        _launcher.BeginErrorReadLine();

        var serial = $"emulator-{ports.Console}";
        Adb = new AdbClient(_layout, _adbServer.Port, serial);
        SetState(EmulatorState.Booting, BootStage.LaunchingEngine);

        var connected = false;
        while (true)
        {
            ct.ThrowIfCancellationRequested();
            if (_launcher.HasExited) throw new EngineExitedException(_launcher.ExitCode);
            if (stopwatch.Elapsed > (Accelerated ? BootTimeout : TimeSpan.FromHours(1)))
                throw new NovaDroidException($"Android did not finish starting within {stopwatch.Elapsed.TotalMinutes:0} minutes.", SuggestionFromLog()
                    ?? "Try the Low performance profile or software graphics. If it still fails, reset the instance's data.");

            _engine ??= FindEngine();
            if (Control is null) TryConnectControl(ports);

            var state = await Adb.ShellAsync("getprop sys.boot_completed; getprop init.svc.zygote", TimeSpan.FromSeconds(8), ct).ConfigureAwait(false);
            if (state.Succeeded)
            {
                if (!connected)
                {
                    connected = true;
                    Advance(BootStage.GuestKernel);
                }

                var lines = state.Output.Replace("\r", "").Split('\n');
                if (lines.Length > 1 && lines[1] == "running") Advance(BootStage.AndroidServices);
                if (lines.Length > 0 && lines[0] == "1" && Control is not null && await ControlRespondsAsync(ct).ConfigureAwait(false)) break;
            }

            await Task.Delay(1500, ct).ConfigureAwait(false);
        }

        BootDuration = stopwatch.Elapsed;
        StartedAt = DateTimeOffset.Now;
        SetState(EmulatorState.Running, BootStage.Ready);
        Log.Info("engine", $"'{Instance.Name}' booted in {stopwatch.Elapsed.TotalSeconds:0.0}s (wifi={wifi}, accelerated={Accelerated})");
        _ = WatchAsync(_launcher);
    }

    /// <summary>
    /// Android is only called ready once the engine has accepted an authenticated request, so a stale
    /// token can never leave the user with a screen that shows nothing and ignores input.
    /// </summary>
    private async Task<bool> ControlRespondsAsync(CancellationToken ct)
    {
        var control = Control;
        if (control is null) return false;
        try
        {
            await control.IsBootedAsync(ct).ConfigureAwait(false);
            return true;
        }
        catch (RpcException ex) when (ex.StatusCode == StatusCode.Unauthenticated)
        {
            Log.Warn("engine", "The engine rejected a stale access token; looking for the current one");
            _rejectedTokens.Add(_controlToken);
            Control = null;
            control.Dispose();
            return false;
        }
        catch (RpcException)
        {
            // The engine's control server is still starting.
            return false;
        }
    }

    /// <summary>Notices the engine disappearing while Android is supposed to be running.</summary>
    private async Task WatchAsync(Process launcher)
    {
        try
        {
            var engine = _engine ?? launcher;
            await engine.WaitForExitAsync().ConfigureAwait(false);
        }
        catch (InvalidOperationException) { return; }

        // A clean power-off from inside Android also ends the process; give StopAsync a chance to claim it.
        await Task.Delay(500).ConfigureAwait(false);
        if (_stopRequested || !ReferenceEquals(launcher, _launcher) || State != EmulatorState.Running) return;

        var exitCode = 0;
        try { exitCode = (_engine ?? launcher).ExitCode; }
        catch (InvalidOperationException) { }

        if (exitCode == 0)
        {
            CleanUpProcesses();
            SetState(EmulatorState.Stopped, BootStage.Preparing);
            return;
        }

        FailureMessage = $"Android stopped unexpectedly (exit code 0x{exitCode:X8}). A report was saved in the logs folder.\n\nStart it again; Android repairs its file system on boot. If it keeps happening, restore a backup or try software graphics.";
        WriteCrashReport("The engine exited while Android was running.");
        CleanUpProcesses();
        SetState(EmulatorState.Failed, BootStage.Preparing);
    }

    public async Task StopAsync()
    {
        _stopRequested = true;
        _bootCancellation?.Cancel();
        await _lifecycle.WaitAsync().ConfigureAwait(false);
        try
        {
            if (_launcher is null)
            {
                SetState(EmulatorState.Stopped, BootStage.Preparing);
                return;
            }

            SetState(EmulatorState.Stopping, Stage);
            var process = _engine ?? _launcher;
            if (Adb is not null && !process.HasExited)
            {
                // Ask Android to power off so its file systems are closed properly.
                await Adb.ShellAsync("reboot -p", TimeSpan.FromSeconds(8)).ConfigureAwait(false);
                if (!await ExitsWithinAsync(process, TimeSpan.FromSeconds(45)).ConfigureAwait(false))
                {
                    Log.Warn("engine", "Android did not power off in time; asking the engine to close");
                    await Adb.RunAsync(["emu", "kill"], TimeSpan.FromSeconds(8)).ConfigureAwait(false);
                    await ExitsWithinAsync(process, TimeSpan.FromSeconds(15)).ConfigureAwait(false);
                }
            }

            CleanUpProcesses();
            SetState(EmulatorState.Stopped, BootStage.Preparing);
            Log.Info("engine", $"'{Instance.Name}' stopped");
        }
        finally
        {
            _lifecycle.Release();
        }
    }

    private static async Task<bool> ExitsWithinAsync(Process process, TimeSpan time)
    {
        using var cancellation = new CancellationTokenSource(time);
        try
        {
            await process.WaitForExitAsync(cancellation.Token).ConfigureAwait(false);
            return true;
        }
        catch (OperationCanceledException) { return false; }
        catch (InvalidOperationException) { return true; }
    }

    private void CleanUpProcesses()
    {
        Control?.Dispose();
        Control = null;
        // Closing the job ends anything the engine left behind.
        _job?.Dispose();
        _job = null;
        // A killed engine cannot remove its own discovery file.
        if (_ports is not null) RemoveDiscoveryFiles(_ports);
        try { _launcher?.WaitForExit(3000); }
        catch (InvalidOperationException) { }
        _launcher?.Dispose();
        _launcher = null;
        _engine?.Dispose();
        _engine = null;
        Adb = null;
        lock (_logTail)
        {
            _engineLog?.Dispose();
            _engineLog = null;
        }
    }

    private Process? FindEngine()
    {
        foreach (var candidate in Process.GetProcesses())
        {
            try
            {
                if (candidate.ProcessName.StartsWith("qemu-system", StringComparison.OrdinalIgnoreCase) && _job?.Contains(candidate) == true)
                {
                    ProcessJob.DisablePowerThrottling(candidate);
                    _ = candidate.Handle; // keep the handle so the exit code stays readable
                    return candidate;
                }
            }
            catch (Exception ex) when (ex is Win32Exception or InvalidOperationException) { }

            candidate.Dispose();
        }

        return null;
    }

    /// <summary>The engine writes its gRPC token to a discovery file once the server is up.</summary>
    private void TryConnectControl(LaunchPorts ports)
    {
        foreach (var directory in PortableEnvironment.DiscoveryDirectories(_layout))
        {
            if (!Directory.Exists(directory)) continue;
            foreach (var file in Directory.EnumerateFiles(directory, "pid_*.ini"))
            {
                try
                {
                    var values = SystemImage.ReadProperties(file);
                    if (values.GetValueOrDefault("grpc.port") != ports.Grpc.ToString() ||
                        values.GetValueOrDefault("port.serial") != ports.Console.ToString()) continue;
                    var token = values.GetValueOrDefault("grpc.token") ?? "";
                    if (_rejectedTokens.Contains(token)) continue;
                    _controlToken = token;
                    Control = new EmulatorControl(ports.Grpc, token);
                    Advance(BootStage.VirtualMachine);
                    return;
                }
                catch (IOException) { }
            }
        }
    }

    /// <summary>Removes discovery files for this session's ports from the portable folder.</summary>
    private void RemoveDiscoveryFiles(LaunchPorts ports)
    {
        // The per-user Windows temp folder also appears in the search list, but belongs to other tools.
        foreach (var directory in PortableEnvironment.DiscoveryDirectories(_layout).Where(d => d.StartsWith(_layout.Root, StringComparison.OrdinalIgnoreCase)))
        {
            if (!Directory.Exists(directory)) continue;
            foreach (var file in Directory.EnumerateFiles(directory, "pid_*.ini"))
            {
                try
                {
                    var values = SystemImage.ReadProperties(file);
                    if (values.GetValueOrDefault("grpc.port") == ports.Grpc.ToString() ||
                        values.GetValueOrDefault("port.serial") == ports.Console.ToString())
                        File.Delete(file);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    Log.Debug("engine", $"Stale discovery file could not be removed: {ex.Message}");
                }
            }
        }
    }

    private void RemoveStaleLocks()
    {
        var avdDir = _layout.AvdDir(Instance.Id);
        if (!Directory.Exists(avdDir)) return;
        foreach (var entry in Directory.EnumerateFileSystemEntries(avdDir, "*.lock"))
        {
            try
            {
                if (Directory.Exists(entry)) Directory.Delete(entry, recursive: true);
                else File.Delete(entry);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                throw new NovaDroidException($"'{Instance.Name}' appears to be running already.",
                    "Close the other NovaDroid window using it, or restart the PC if a previous session did not exit.", ex);
            }
        }
    }

    private void OpenEngineLog(IEnumerable<string> arguments)
    {
        lock (_logTail)
        {
            _logTail.Clear();
            Directory.CreateDirectory(_layout.LogsDir);
            if (File.Exists(EngineLogFile)) File.Move(EngineLogFile, EngineLogFile + ".previous", overwrite: true);
            _engineLog = new StreamWriter(new FileStream(EngineLogFile, FileMode.Create, FileAccess.Write, FileShare.ReadWrite), Encoding.UTF8)
            {
                AutoFlush = true,
            };
            _engineLog.WriteLine($"{DateTimeOffset.Now:O} emulator {string.Join(' ', arguments)}");
        }
    }

    private void OnEngineLine(string? line)
    {
        if (line is null) return;
        // The adb public key is long and uninteresting.
        if (line.Contains("adb public key") || line.Contains("adb.pubkey")) return;

        lock (_logTail)
        {
            _engineLog?.WriteLine($"{DateTime.Now:HH:mm:ss.fff} {line}");
            _logTail.Enqueue(line);
            while (_logTail.Count > 200) _logTail.Dequeue();
        }

        if (line.Contains("Graphics Adapter Android Emulator") || line.Contains("Graphics Adapter "))
        {
            var index = line.IndexOf("Graphics Adapter ", StringComparison.Ordinal);
            var text = line[(index + "Graphics Adapter ".Length)..].Trim();
            if (!text.StartsWith("Vendor", StringComparison.Ordinal)) GraphicsDescription = text;
        }
    }

    private string? SuggestionFromLog()
    {
        string all;
        lock (_logTail) all = string.Join('\n', _logTail);
        return Suggest(all);
    }

    internal static string? Suggest(string engineLog)
    {
        bool Has(string text) => engineLog.Contains(text, StringComparison.OrdinalIgnoreCase);
        if (Has("WHPX") && (Has("failed") || Has("not usable")))
            return "Windows Hypervisor Platform did not respond. Check that it is enabled and restart the PC.";
        if (Has("requires hardware acceleration") || Has("x86_64 emulation currently requires"))
            return "Hardware virtualization is required for this image. Enable Windows Hypervisor Platform.";
        if (Has("not enough space") || Has("No space left"))
            return "The drive is full. Free space and try again.";
        if (Has("Not enough memory") || Has("failed to allocate") || Has("cannot allocate memory"))
            return "The PC is short of memory. Close other programs or lower the RAM for this instance.";
        if (Has("could not initialize OpenGL") || Has("Failed to initialize EGL") || Has("vulkan device lost") || Has("GPU driver"))
            return "The graphics driver could not be used. Set Graphics to 'Software' in this instance's settings, or update the driver.";
        if (Has("qcow2") && (Has("corrupt") || Has("Could not open")))
            return "A virtual disk appears damaged. Restore a backup or reset the instance's data.";
        return null;
    }

    private void WriteCrashReport(string reason)
    {
        try
        {
            Directory.CreateDirectory(_layout.CrashDir);
            string tail;
            lock (_logTail) tail = string.Join(Environment.NewLine, _logTail);
            File.WriteAllText(Path.Combine(_layout.CrashDir, $"{DateTime.Now:yyyyMMdd-HHmmss}-{Instance.Id}.txt"),
                $"""
                 NovaDroid crash report (stored locally only)
                 Time:        {DateTimeOffset.Now:O}
                 Reason:      {reason}
                 Instance:    {Instance.Name} ({Instance.Id})
                 Image:       {Image.Id}
                 Hardware:    {Hardware.CpuCores} cores, {Hardware.RamMb} MB, {Hardware.Width}x{Hardware.Height}
                 Wi-Fi:       {UsingWifi}   Accelerated: {Accelerated}   Hardware graphics: {UsingHardwareGraphics}
                 Boot stage:  {Stage}

                 Last engine output:
                 {tail}
                 """);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Log.Warn("engine", "Crash report could not be written", ex);
        }
    }

    private void Advance(BootStage stage)
    {
        if (stage > Stage) SetState(State, stage);
    }

    private void SetState(EmulatorState state, BootStage stage)
    {
        State = state;
        Stage = stage;
        Changed?.Invoke(this);
    }

    public async ValueTask DisposeAsync()
    {
        if (_launcher is not null) await StopAsync().ConfigureAwait(false);
    }

    private sealed class EngineExitedException(int exitCode) : Exception($"The engine exited with code 0x{exitCode:X8}")
    {
        public int ExitCode { get; } = exitCode;
    }
}
