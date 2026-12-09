namespace NovaDroid.Core.Paths;

/// <summary>
/// Every file NovaDroid creates lives under one root folder so the folder can be
/// moved or carried on an external drive. All paths are derived from <see cref="Root"/>
/// at run time; nothing absolute is stored in configuration.
/// </summary>
public sealed class PortableLayout
{
    public const string RootOverrideVariable = "NOVADROID_ROOT";

    public PortableLayout(string root) => Root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(root));

    public string Root { get; }

    public string RuntimeDir => Path.Combine(Root, "runtime");
    public string EmulatorDir => Path.Combine(RuntimeDir, "emulator");
    public string EmulatorExe => Path.Combine(EmulatorDir, "emulator.exe");
    public string PlatformToolsDir => Path.Combine(RuntimeDir, "platform-tools");
    public string AdbExe => Path.Combine(PlatformToolsDir, "adb.exe");

    /// <summary>Acts as ANDROID_SDK_ROOT for the emulator.</summary>
    public string AndroidDir => Path.Combine(Root, "android");
    public string SystemImagesDir => Path.Combine(AndroidDir, "system-images");

    public string AssetsDir => Path.Combine(Root, "assets");
    public string HelperJar => Path.Combine(AssetsDir, "nova-helper.jar");
    public string RuntimeManifest => Path.Combine(AssetsDir, "runtime-manifest.json");

    public string ConfigDir => Path.Combine(Root, "config");
    public string SettingsFile => Path.Combine(ConfigDir, "settings.json");
    public string InstancesFile => Path.Combine(ConfigDir, "instances.json");
    public string KeyMapsDir => Path.Combine(ConfigDir, "keymaps");

    public string DataDir => Path.Combine(Root, "data");
    public string AvdHome => Path.Combine(DataDir, "avd");
    public string UserDir => Path.Combine(DataDir, "user");
    public string TempDir => Path.Combine(DataDir, "tmp");
    public string LocalAppDataDir => Path.Combine(TempDir, "local");
    /// <summary>TEMP as seen by the engine. It only accepts shared-memory files from inside here.</summary>
    public string EngineTempDir => Path.Combine(LocalAppDataDir, "Temp");
    public string DownloadsDir => Path.Combine(DataDir, "downloads");
    public string SharedDir => Path.Combine(DataDir, "shared");
    public string ScreenshotsDir => Path.Combine(DataDir, "screenshots");
    public string BackupsDir => Path.Combine(DataDir, "backups");

    public string LogsDir => Path.Combine(Root, "logs");
    public string CrashDir => Path.Combine(LogsDir, "crashes");

    public string AvdDir(string instanceId) => Path.Combine(AvdHome, instanceId + ".avd");
    public string AvdIni(string instanceId) => Path.Combine(AvdHome, instanceId + ".ini");
    public string SystemImageDir(string relative) => Path.Combine(AndroidDir, relative);

    public void EnsureDirectories()
    {
        foreach (var dir in new[]
                 {
                     RuntimeDir, AndroidDir, SystemImagesDir, AssetsDir, ConfigDir, KeyMapsDir, DataDir, AvdHome,
                     UserDir, TempDir, DownloadsDir, SharedDir, ScreenshotsDir, BackupsDir, LogsDir, CrashDir,
                     // The emulator refuses an SDK root that has no platforms/platform-tools folders.
                     Path.Combine(AndroidDir, "platforms"), Path.Combine(AndroidDir, "platform-tools"),
                 })
        {
            Directory.CreateDirectory(dir);
        }
    }

    /// <summary>
    /// The folder that holds NovaDroid.exe. <c>NOVADROID_ROOT</c> overrides it for development and tests.
    /// </summary>
    public static PortableLayout Locate()
    {
        var overridden = Environment.GetEnvironmentVariable(RootOverrideVariable);
        if (!string.IsNullOrWhiteSpace(overridden))
            return new PortableLayout(overridden);
        var exeDir = Path.GetDirectoryName(Environment.ProcessPath);
        return new PortableLayout(string.IsNullOrEmpty(exeDir) ? AppContext.BaseDirectory : exeDir);
    }

    /// <summary>Problems with the chosen location that the user should hear about before they bite.</summary>
    public IReadOnlyList<string> LocationWarnings()
    {
        var warnings = new List<string>();
        if (Root.Any(c => c > 127))
            warnings.Add("The folder path contains non-English characters. The Android engine may fail to start; move NovaDroid to a plain path such as D:\\NovaDroid.");
        if (Root.Length > 110)
            warnings.Add("The folder path is very long and some Android files may exceed Windows path limits. Move NovaDroid closer to the drive root.");
        if (Root.Contains("OneDrive", StringComparison.OrdinalIgnoreCase) || Root.Contains("Dropbox", StringComparison.OrdinalIgnoreCase))
            warnings.Add("NovaDroid is inside a cloud-synced folder. Android disks are several gigabytes and syncing them while running can corrupt them.");
        try
        {
            var drive = new DriveInfo(Path.GetPathRoot(Root)!);
            if (drive.DriveFormat.StartsWith("FAT", StringComparison.OrdinalIgnoreCase))
                warnings.Add($"The drive is formatted as {drive.DriveFormat}, which cannot hold files over 4 GB. Use an NTFS or exFAT drive.");
        }
        catch (Exception ex) when (ex is IOException or ArgumentException or UnauthorizedAccessException)
        {
            // Network or unusual drives: no format information, nothing to warn about.
        }

        return warnings;
    }
}
