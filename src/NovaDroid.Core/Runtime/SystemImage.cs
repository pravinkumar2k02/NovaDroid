using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Runtime;

/// <summary>A system image found on disk under android\system-images.</summary>
public sealed record SystemImage(string Id, string ApiDirectory, string Tag, string Abi, int ApiLevel, IReadOnlyList<string> Abis, string AndroidRelease)
{
    public bool HasPlayStore => Tag.Contains("playstore", StringComparison.OrdinalIgnoreCase);

    /// <summary>Path relative to the SDK root, in the form config.ini expects.</summary>
    public string SysDir => $@"system-images\{ApiDirectory}\{Tag}\{Abi}\";

    public string Flavor => Tag switch
    {
        "default" => "Open source (AOSP)",
        "google_apis" => "Google APIs",
        "google_apis_playstore" => "Google Play",
        "google_apis_ps16k" => "Google APIs",
        "google_apis_playstore_ps16k" => "Google Play",
        _ => Tag,
    };

    public string DisplayName => $"Android {AndroidRelease} · {Flavor}";

    public static IReadOnlyList<SystemImage> Scan(PortableLayout layout)
    {
        var result = new List<SystemImage>();
        if (!Directory.Exists(layout.SystemImagesDir)) return result;

        foreach (var apiDir in Directory.EnumerateDirectories(layout.SystemImagesDir))
        foreach (var tagDir in Directory.EnumerateDirectories(apiDir))
        foreach (var abiDir in Directory.EnumerateDirectories(tagDir))
        {
            if (!File.Exists(Path.Combine(abiDir, "system.img"))) continue;
            result.Add(Read(abiDir, Path.GetFileName(apiDir), Path.GetFileName(tagDir), Path.GetFileName(abiDir)));
        }

        return result.OrderByDescending(i => i.ApiLevel).ThenBy(i => i.Tag, StringComparer.Ordinal).ToList();
    }

    private static SystemImage Read(string directory, string apiDir, string tag, string abi)
    {
        var props = ReadProperties(Path.Combine(directory, "build.prop"));
        var apiText = props.GetValueOrDefault("ro.system.build.version.sdk") ?? props.GetValueOrDefault("ro.build.version.sdk");
        if (!int.TryParse(apiText, out var api))
            int.TryParse(apiDir.Replace("android-", "").Split('.', '-')[0], out api);

        var abis = (props.GetValueOrDefault("ro.system.product.cpu.abilist") ?? props.GetValueOrDefault("ro.product.cpu.abilist") ?? abi)
            .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        var release = props.GetValueOrDefault("ro.system.build.version.release")
                      ?? props.GetValueOrDefault("ro.build.version.release") ?? api.ToString();
        // API 32 reports itself as "12", the same as API 31.
        if (api == 32) release = "12L";
        // Point releases such as android-37.1 report the same number as the release before them.
        var dot = apiDir.IndexOf('.');
        if (dot > 0 && apiDir[(dot + 1)..] is var minor && minor != "0" && !release.Contains('.')) release += "." + minor;

        return new SystemImage($"system-images;{apiDir};{tag};{abi}", apiDir, tag, abi, api, abis, release);
    }

    internal static Dictionary<string, string> ReadProperties(string file)
    {
        var result = new Dictionary<string, string>(StringComparer.Ordinal);
        if (!File.Exists(file)) return result;
        foreach (var line in File.ReadLines(file))
        {
            if (line.Length == 0 || line[0] == '#') continue;
            var equals = line.IndexOf('=');
            if (equals > 0) result[line[..equals].Trim()] = line[(equals + 1)..].Trim();
        }

        return result;
    }
}
