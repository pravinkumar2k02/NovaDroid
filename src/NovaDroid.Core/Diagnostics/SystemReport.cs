using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Text;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Diagnostics;

/// <summary>Readiness checks for this PC and folder, and a support bundle the user can review.</summary>
public static class SystemReport
{
    public static IReadOnlyList<Check> Checks(PortableLayout layout, HostInfo host)
    {
        static Check Make(string name, bool ok, string detail) => new(name, ok ? CheckState.Pass : CheckState.Fail, detail);

        var images = SystemImage.Scan(layout);
        var checks = new List<Check>
        {
            Make("Processor architecture", host.IsEngineSupported,
                host.IsEngineSupported ? $"{host.Architecture}: {host.CpuName}" : $"{host.Architecture} is not supported by the engine."),
            Make("Windows version", Environment.OSVersion.Version.Build >= 17763, host.WindowsVersion),
            Make("Hardware virtualization", host.Virtualization == VirtualizationState.Available,
                HostInfo.DescribeVirtualization(host.Virtualization)),
            Make("Memory", host.TotalRamMb >= 7600, $"{host.TotalRamMb / 1024.0:0.#} GB installed, {host.AvailableRamMb / 1024.0:0.#} GB free"),
            Make("Free disk space", host.FreeDiskGb >= 4, $"{host.FreeDiskGb:0.0} GB free on the NovaDroid drive"),
            Make("Graphics adapter", host.Gpus.Count > 0, host.Gpus.Count > 0 ? string.Join(", ", host.Gpus) : "None reported; software rendering will be used."),
            Make("Android engine", File.Exists(layout.EmulatorExe), File.Exists(layout.EmulatorExe) ? "Installed" : "Not downloaded yet"),
            Make("Android debug bridge", File.Exists(layout.AdbExe), File.Exists(layout.AdbExe) ? "Installed" : "Not downloaded yet"),
            Make("System images", images.Count > 0, images.Count > 0 ? string.Join(", ", images.Select(i => i.DisplayName)) : "None downloaded yet"),
            Make("Guest helper", File.Exists(layout.HelperJar), File.Exists(layout.HelperJar) ? "assets\\nova-helper.jar" : "assets\\nova-helper.jar is missing"),
        };

        var warnings = layout.LocationWarnings();
        checks.Add(Make("Folder location", warnings.Count == 0, warnings.Count == 0 ? "No problems found" : string.Join(" ", warnings)));
        return checks;
    }

    public static string Summary(PortableLayout layout, HostInfo host, string appVersion)
    {
        var text = new StringBuilder();
        text.AppendLine($"NovaDroid {appVersion}");
        text.AppendLine($"Generated {DateTimeOffset.Now:O}");
        text.AppendLine($"{host.WindowsVersion}, {RuntimeInformation.OSArchitecture}, .NET {Environment.Version}");
        text.AppendLine();
        foreach (var check in Checks(layout, host))
            text.AppendLine($"[{(check.State == CheckState.Pass ? "ok" : "!!")}] {check.Name}: {check.Detail}");
        return text.ToString();
    }

    /// <summary>Removes the Windows account and computer names before a file leaves the folder.</summary>
    internal static string Redact(string text, string userProfile, string userName, string machineName)
    {
        if (userProfile.Length > 3)
        {
            text = text.Replace(userProfile, "%USERPROFILE%", StringComparison.OrdinalIgnoreCase);
            text = text.Replace(userProfile.Replace(@"\", @"\\"), "%USERPROFILE%", StringComparison.OrdinalIgnoreCase);
            text = text.Replace(userProfile.Replace('\\', '/'), "%USERPROFILE%", StringComparison.OrdinalIgnoreCase);
        }

        // Very short names would match inside ordinary words.
        if (userName.Length >= 4) text = text.Replace(userName, "<user>", StringComparison.OrdinalIgnoreCase);
        if (machineName.Length >= 4) text = text.Replace(machineName, "<computer>", StringComparison.OrdinalIgnoreCase);
        return text;
    }

    /// <summary>Zips the logs, crash reports and settings. No Android data, APKs or screenshots are included.</summary>
    public static string Export(PortableLayout layout, HostInfo host, string appVersion)
    {
        Directory.CreateDirectory(layout.DataDir);
        var target = Path.Combine(layout.DataDir, $"novadroid-diagnostics-{DateTime.Now:yyyyMMdd-HHmmss}.zip");
        var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

        using var zip = ZipFile.Open(target, ZipArchiveMode.Create);
        void Add(string name, string content)
        {
            using var writer = new StreamWriter(zip.CreateEntry(name).Open(), new UTF8Encoding(false));
            writer.Write(Redact(content, profile, Environment.UserName, Environment.MachineName));
        }

        Add("system.txt", Summary(layout, host, appVersion));
        foreach (var (folder, prefix) in new[] { (layout.LogsDir, "logs/"), (layout.CrashDir, "logs/crashes/"), (layout.ConfigDir, "config/") })
        {
            if (!Directory.Exists(folder)) continue;
            foreach (var file in Directory.EnumerateFiles(folder))
            {
                try
                {
                    // The engine may still be writing its log.
                    using var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                    if (stream.Length > 8 * 1024 * 1024) stream.Seek(-8 * 1024 * 1024, SeekOrigin.End);
                    using var reader = new StreamReader(stream);
                    Add(prefix + Path.GetFileName(file), reader.ReadToEnd());
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    Add(prefix + Path.GetFileName(file) + ".unreadable.txt", ex.Message);
                }
            }
        }

        return target;
    }
}
