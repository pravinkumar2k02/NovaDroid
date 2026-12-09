using System.Text.Json;
using System.Text.RegularExpressions;
using NovaDroid.Core.Config;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Guest;

public sealed class InstalledApp
{
    public string Package { get; set; } = "";
    public string Label { get; set; } = "";
    public string Activity { get; set; } = "";
    public string Version { get; set; } = "";
    public bool System { get; set; }
    public long ApkBytes { get; set; }
    /// <summary>Code plus data as Android reports it, or -1 when it did not say.</summary>
    public long TotalBytes { get; set; } = -1;
    public string Icon { get; set; } = "";
}

public sealed record InstallResult(bool Success, string Title, string Detail, string? PackageName = null);

public sealed record StorageReport(long TotalBytes, long UsedBytes, long FreeBytes);

/// <summary>Install, list, launch and remove apps through Android's own package manager.</summary>
public sealed partial class AppManager(PortableLayout layout, AdbClient adb, DeviceProfile device)
{
    private const string RemoteHelper = "/data/local/tmp/nova-helper.jar";
    private bool _helperPushed;

    public DeviceProfile Device => device;

    public async Task<InstallResult> InstallAsync(IReadOnlyList<string> files, IProgress<string>? progress = null, CancellationToken ct = default)
    {
        string? workDirectory = null;
        try
        {
            progress?.Report("Checking the package");
            IReadOnlyList<string> apks = files;
            if (files.Count == 1 && ApkInspector.IsBundle(files[0]))
            {
                workDirectory = Path.Combine(layout.TempDir, "bundle-" + Guid.NewGuid().ToString("N"));
                apks = await Task.Run(() => ApkInspector.ExtractBundle(files[0], workDirectory, device), ct).ConfigureAwait(false);
            }

            var infos = await Task.Run(() => apks.Select(ApkInspector.Read).ToList(), ct).ConfigureAwait(false);
            var package = infos[0].PackageName;
            if (infos.Any(i => i.PackageName != package))
                return new InstallResult(false, "These files belong to different apps", "Install one app at a time.");
            var baseApk = infos.FirstOrDefault(i => i.SplitName is null);
            if (baseApk is null)
                return new InstallResult(false, "Missing dependencies",
                    "This is only one part of a split app. Select the base APK together with its parts, or use the .apks/.xapk bundle.", package);

            var free = (await StorageAsync(ct).ConfigureAwait(false))?.FreeBytes ?? long.MaxValue;
            foreach (var info in infos)
                if (ApkInspector.Check(info, device, free) is { } problem)
                    return new InstallResult(false, problem.Title, problem.Explanation, package);

            progress?.Report($"Installing {package}");
            var arguments = new List<string> { apks.Count == 1 ? "install" : "install-multiple", "-r" };
            arguments.AddRange(apks);
            var result = await adb.RunAsync(arguments, TimeSpan.FromMinutes(10), ct).ConfigureAwait(false);
            var outcome = InterpretInstall(result.ExitCode, result.Combined, package);
            Log.Info("apps", $"Install {package}: {(outcome.Success ? "success" : outcome.Title + " - " + outcome.Detail)}");
            return outcome;
        }
        catch (NovaDroidException ex)
        {
            return new InstallResult(false, ex.Message, ex.Suggestion ?? "");
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return new InstallResult(false, "The file could not be read", ex.Message);
        }
        finally
        {
            if (workDirectory is not null && Directory.Exists(workDirectory))
            {
                try { Directory.Delete(workDirectory, recursive: true); }
                catch (IOException) { }
            }
        }
    }

    [GeneratedRegex(@"INSTALL_[A-Z0-9_]+")]
    private static partial Regex FailureCode();

    /// <summary>Success is only reported when the package manager says so.</summary>
    internal static InstallResult InterpretInstall(int exitCode, string output, string package)
    {
        var succeeded = exitCode == 0 && output.Split('\n').Any(l => l.Trim() == "Success");
        if (succeeded) return new InstallResult(true, "Installed", $"{package} is ready to use.", package);

        var code = FailureCode().Match(output).Value;
        var (title, detail) = code switch
        {
            "INSTALL_FAILED_INSUFFICIENT_STORAGE" => ("Not enough storage", "Remove some apps or files in Android, or create an instance with more storage."),
            "INSTALL_FAILED_NO_MATCHING_ABIS" => ("Unsupported processor architecture", "The app has no code for this instance's processor."),
            "INSTALL_FAILED_OLDER_SDK" => ("Needs a newer Android version", "The app requires a newer Android than this instance runs."),
            "INSTALL_FAILED_DEPRECATED_SDK_VERSION" => ("App is too old", "Android blocks apps built for very old versions."),
            "INSTALL_FAILED_UPDATE_INCOMPATIBLE" => ("Signature differs from the installed copy", "Uninstall the existing app first (its data will be removed), then install again."),
            "INSTALL_FAILED_VERSION_DOWNGRADE" => ("A newer version is installed", "Uninstall it first if you really want the older one."),
            "INSTALL_FAILED_MISSING_SPLIT" or "INSTALL_FAILED_MISSING_SHARED_LIBRARY" => ("Missing dependencies", "The app needs additional split APKs or a library that this image does not include."),
            "INSTALL_FAILED_VERIFICATION_FAILURE" or "INSTALL_FAILED_VERIFICATION_TIMEOUT" => ("Blocked by verification", "Android's package verifier rejected the app."),
            "INSTALL_FAILED_TEST_ONLY" => ("Test-only build", "This APK is marked for testing only."),
            _ when code.StartsWith("INSTALL_PARSE_FAILED", StringComparison.Ordinal) => ("Invalid APK", "Android could not read the package; it may be damaged or unsigned."),
            _ => ("Installation failed", output.Trim().Length == 0 ? "Android gave no reason." : Tail(output)),
        };
        return new InstallResult(false, title, code.Length > 0 ? $"{detail} ({code})" : detail, package);

        static string Tail(string text)
        {
            var trimmed = text.Trim();
            return trimmed.Length <= 400 ? trimmed : trimmed[^400..];
        }
    }

    private async Task EnsureHelperAsync(CancellationToken ct)
    {
        if (_helperPushed) return;
        if (!File.Exists(layout.HelperJar)) throw new NovaDroidException("assets\\nova-helper.jar is missing.", "Unzip NovaDroid again.");
        var push = await adb.RunAsync(["push", layout.HelperJar, RemoteHelper], TimeSpan.FromSeconds(60), ct).ConfigureAwait(false);
        if (!push.Succeeded) throw new NovaDroidException("The helper could not be copied to Android.", push.Combined.Trim());
        _helperPushed = true;
    }

    internal async Task<string> RunHelperAsync(string arguments, CancellationToken ct)
    {
        await EnsureHelperAsync(ct).ConfigureAwait(false);
        var result = await adb.ShellAsync(
            $"CLASSPATH={RemoteHelper} app_process / com.novadroid.helper.NovaHelper {arguments}",
            TimeSpan.FromSeconds(60), ct).ConfigureAwait(false);
        return result.Output;
    }

    public async Task<IReadOnlyList<InstalledApp>> ListAsync(CancellationToken ct = default)
    {
        var output = await RunHelperAsync("apps", ct).ConfigureAwait(false);
        var lines = output.Split('\n').Select(l => l.Trim()).ToList();
        if (!lines.Contains("END"))
            throw new NovaDroidException("Android did not return the app list.", lines.FirstOrDefault(l => l.StartsWith("ERR")));
        var apps = new List<InstalledApp>();
        foreach (var line in lines.Where(l => l.StartsWith('{')))
        {
            try
            {
                if (JsonSerializer.Deserialize<InstalledApp>(line, ConfigStore.Json) is { } app) apps.Add(app);
            }
            catch (JsonException ex)
            {
                Log.Warn("apps", "An app entry could not be read", ex);
            }
        }

        return apps.OrderBy(a => a.System).ThenBy(a => a.Label, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    private static string RequirePackage(string package) =>
        ApkInspector.IsValidPackageName(package) ? package : throw new NovaDroidException($"'{package}' is not a valid package name.");

    public async Task LaunchAsync(InstalledApp app, CancellationToken ct = default)
    {
        var component = $"{RequirePackage(app.Package)}/{app.Activity}";
        var result = app.Activity.Length > 0
            ? await adb.ShellAsync($"am start -n {AdbClient.Quote(component)}", ct: ct).ConfigureAwait(false)
            : await adb.ShellAsync($"monkey -p {app.Package} -c android.intent.category.LAUNCHER 1", ct: ct).ConfigureAwait(false);
        if (!result.Succeeded || result.Combined.Contains("Error:") || result.Combined.Contains("No activities found"))
            throw new NovaDroidException($"{app.Label} could not be opened.", result.Combined.Trim());
    }

    public async Task StopAsync(string package, CancellationToken ct = default) =>
        await adb.ShellAsync($"am force-stop {RequirePackage(package)}", ct: ct).ConfigureAwait(false);

    public async Task UninstallAsync(string package, CancellationToken ct = default)
    {
        var result = await adb.RunAsync(["uninstall", RequirePackage(package)], TimeSpan.FromMinutes(2), ct).ConfigureAwait(false);
        if (!result.Combined.Contains("Success"))
            throw new NovaDroidException($"{package} could not be removed.",
                "Apps that are part of the system image cannot be uninstalled. " + result.Combined.Trim());
        Log.Info("apps", $"Uninstalled {package}");
    }

    public async Task<bool> IsRunningAsync(string package, CancellationToken ct = default)
    {
        var result = await adb.ShellAsync($"pidof {RequirePackage(package)}", ct: ct).ConfigureAwait(false);
        return result.Succeeded && result.Output.Trim().Length > 0;
    }

    public async Task<StorageReport?> StorageAsync(CancellationToken ct = default)
    {
        var df = await adb.ShellAsync("df -k /data", ct: ct).ConfigureAwait(false);
        var parsed = ParseDf(df.Output);
        return parsed is null ? null : new StorageReport(parsed.Value.Total, parsed.Value.Used, parsed.Value.Free);
    }

    internal static (long Total, long Used, long Free)? ParseDf(string output)
    {
        var line = output.Split('\n').Select(l => l.Trim()).LastOrDefault(l => l.Contains("/data"));
        var parts = line?.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (parts is { Length: >= 4 } && long.TryParse(parts[1], out var total) && long.TryParse(parts[2], out var used)
            && long.TryParse(parts[3], out var free))
            return (total * 1024, used * 1024, free * 1024);
        return null;
    }
}
