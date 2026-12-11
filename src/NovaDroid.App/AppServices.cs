using NovaDroid.Core;
using NovaDroid.Core.Config;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;

namespace NovaDroid.App;

/// <summary>The long-lived objects shared by every page.</summary>
public static class AppServices
{
    private static readonly Dictionary<string, EmulatorSession> Sessions = [];

    public static PortableLayout Layout { get; private set; } = null!;
    public static ConfigStore Store { get; private set; } = null!;
    public static AppSettings Settings { get; private set; } = null!;
    public static InstanceManager Instances { get; private set; } = null!;
    public static AdbServer Adb { get; private set; } = null!;
    public static RuntimeManifest Manifest { get; private set; } = null!;
    public static HostInfo Host { get; private set; } = null!;
    public static IReadOnlyList<SystemImage> Images { get; private set; } = [];

    /// <summary>Raised when the selected instance or any session changes. May fire on any thread.</summary>
    public static event Action? StateChanged;
    public static event Action<string>? Notice;

    public static void Initialize(PortableLayout layout)
    {
        Layout = layout;
        Store = new ConfigStore(layout);
        Settings = Store.LoadSettings();
        Instances = new InstanceManager(layout, Store);
        Adb = new AdbServer(layout);
        Manifest = RuntimeManifest.Load(layout);
        Manifest.Add(ImageCatalog.LoadCached(layout));
        Host = HostInfo.Detect(layout.Root);
        RefreshImages();
    }

    /// <summary>Asks Google which Android versions exist, adds new ones and remembers them for offline use.</summary>
    public static async Task UpdateImageListAsync()
    {
        var installer = new RuntimeInstaller(Layout, Manifest);
        var published = await Task.Run(() => installer.FetchImagesAsync(CancellationToken.None));
        ImageCatalog.Save(Layout, published);
        Manifest.Add(published);
    }

    public static void RefreshHost() => Host = HostInfo.Detect(Layout.Root);

    public static void RefreshImages() => Images = SystemImage.Scan(Layout);

    public static bool EngineInstalled => File.Exists(Layout.EmulatorExe) && File.Exists(Layout.AdbExe);

    /// <summary>True until the engine and at least one instance with an installed image exist.</summary>
    public static bool NeedsSetup => !EngineInstalled || !Instances.Instances.Any(i => ImageFor(i) is not null);

    public static InstanceConfig? Selected =>
        Instances.Find(Settings.SelectedInstanceId) ?? Instances.Instances.FirstOrDefault();

    public static void Select(InstanceConfig instance)
    {
        Settings.SelectedInstanceId = instance.Id;
        SaveSettings();
        StateChanged?.Invoke();
    }

    public static void SaveSettings() => Store.SaveSettings(Settings);

    public static SystemImage? ImageFor(InstanceConfig instance) => Images.FirstOrDefault(i => i.Id == instance.ImageId);

    public static EmulatorSession? SessionFor(InstanceConfig? instance) =>
        instance is not null && Sessions.TryGetValue(instance.Id, out var session) ? session : null;

    public static EmulatorSession? Current => SessionFor(Selected);

    public static bool IsActive(InstanceConfig? instance) =>
        SessionFor(instance)?.State is EmulatorState.Starting or EmulatorState.Booting or EmulatorState.Running or EmulatorState.Stopping;

    public static AppManager? AppsFor(EmulatorSession? session) =>
        session is { State: EmulatorState.Running, Adb: { } adb }
            ? new AppManager(Layout, adb, new DeviceProfile(session.Image.ApiLevel, session.Image.Abis))
            : null;

    public static async Task StartAsync(InstanceConfig instance, bool wipeData = false)
    {
        if (IsActive(instance)) return;
        var image = ImageFor(instance)
                    ?? throw new NovaDroidException($"The Android image for '{instance.Name}' is not installed.", "Open Settings and download it again.");
        RefreshHost();

        // Several instances at once must still leave room for Windows.
        var hardware = PerformancePlanner.Plan(instance, Host);
        var running = Sessions.Values.Where(s => s.State is not (EmulatorState.Stopped or EmulatorState.Failed)).ToList();
        if (running.Count > 0 && running.Sum(s => s.Hardware.RamMb) + hardware.RamMb > PerformancePlanner.MaxRamMb(Host))
            throw new NovaDroidException("Not enough memory to run another instance.",
                "Stop a running instance, or lower the RAM assigned to each.");

        if (SessionFor(instance) is { } previous) await previous.DisposeAsync();
        var session = new EmulatorSession(Layout, Adb, instance, image, hardware);
        session.Changed += _ => StateChanged?.Invoke();
        session.Notice += text => Notice?.Invoke(text);
        Sessions[instance.Id] = session;
        StateChanged?.Invoke();
        try
        {
            await Task.Run(() => session.StartAsync(wipeData));
        }
        catch (OperationCanceledException) { }
        finally
        {
            // Persists a remembered Wi-Fi fallback.
            Instances.Save();
            StateChanged?.Invoke();
        }
    }

    public static async Task StopAsync(InstanceConfig? instance)
    {
        if (SessionFor(instance) is { } session) await Task.Run(session.StopAsync);
        StateChanged?.Invoke();
    }

    public static async Task StopAllAsync() =>
        await Task.WhenAll(Sessions.Values.Select(s => Task.Run(s.StopAsync)).ToList());

    public static bool AnyRunning =>
        Sessions.Values.Any(s => s.State is EmulatorState.Starting or EmulatorState.Booting or EmulatorState.Running);

    public static void Shutdown()
    {
        try
        {
            if (Sessions.Count > 0) Task.Run(StopAllAsync).Wait(TimeSpan.FromSeconds(60));
        }
        catch (AggregateException ex)
        {
            Log.Warn("app", "Stopping Android on exit failed", ex);
        }

        // Disposing the adb server's job ends it; nothing is left in the background.
        Adb?.Dispose();
    }
}
