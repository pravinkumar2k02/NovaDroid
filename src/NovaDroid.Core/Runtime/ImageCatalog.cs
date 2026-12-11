using System.Text.RegularExpressions;
using System.Xml.Linq;
using NovaDroid.Core.Config;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Runtime;

/// <summary>
/// Google's own list of Android images, so a new Android version shows up in NovaDroid as soon as
/// Google publishes it. Finished releases only: betas, previews and canaries are left out.
/// </summary>
public static partial class ImageCatalog
{
    private const int OldestApi = 28;

    public static readonly IReadOnlyList<string> IndexFolders =
        ["sys-img/android/", "sys-img/google_apis/", "sys-img/google_apis_playstore/"];

    // "android-37.0" is a release. "android-38.0-beta1", "android-CANARY" and "android-36-ext19" do not match.
    // Google marks some betas as stable, so the name is what has to be checked.
    [GeneratedRegex(@"^system-images;(android-(\d{2})(?:\.(\d))?);(default|google_apis|google_apis_playstore)(_ps16k)?;x86_64$")]
    private static partial Regex PackagePath();

    [GeneratedRegex(@"^[A-Za-z0-9._-]+\.zip$")]
    private static partial Regex ArchiveName();

    [GeneratedRegex("^[0-9a-f]{40}$")]
    private static partial Regex Sha1Text();

    public static string CacheFile(PortableLayout layout) => Path.Combine(layout.ConfigDir, "android-versions.json");

    /// <summary>The list as it was when Google was last asked; empty before the first time.</summary>
    public static List<RuntimePackage> LoadCached(PortableLayout layout) =>
        ConfigStore.Load<List<RuntimePackage>>(CacheFile(layout)) ?? [];

    public static void Save(PortableLayout layout, IReadOnlyList<RuntimePackage> images) =>
        ConfigStore.Save(CacheFile(layout), images);

    /// <summary>The images in one of Google's index files that an engine of the given version can run.</summary>
    internal static List<RuntimePackage> Parse(string indexXml, string indexFolder, Version engine)
    {
        var result = new List<RuntimePackage>();
        foreach (var package in XDocument.Parse(indexXml).Root?.Elements("remotePackage") ?? [])
        {
            var id = (string?)package.Attribute("path") ?? "";
            var match = PackagePath().Match(id);
            if (!match.Success || (string?)package.Attribute("obsolete") == "true") continue;
            if ((string?)package.Element("channelRef")?.Attribute("ref") is { } channel && channel != "channel-0") continue;
            var api = int.Parse(match.Groups[2].Value);
            if (api < OldestApi || NeededEngine(package) > engine) continue;

            var archive = package.Element("archives")?.Elements("archive")
                .FirstOrDefault(a => a.Element("host-os") is null || a.Element("host-os")!.Value == "windows")
                ?.Element("complete");
            var file = archive?.Element("url")?.Value ?? "";
            var sha1 = archive?.Element("checksum")?.Value ?? "";
            var license = (string?)package.Element("uses-license")?.Attribute("ref") ?? "";
            if (!long.TryParse(archive?.Element("size")?.Value, out var size) || size <= 0) continue;
            if (!ArchiveName().IsMatch(file) || !Sha1Text().IsMatch(sha1) || license.Length == 0) continue;

            var minor = match.Groups[3].Success ? int.Parse(match.Groups[3].Value) : 0;
            var version = VersionName(api, minor);
            var flavor = match.Groups[4].Value;
            var largePages = match.Groups[5].Success;
            var (name, description) = flavor switch
            {
                "default" => ($"Android {version}, open source (AOSP)", "Plain Android with no Google apps or services."),
                "google_apis" => ($"Android {version} with Google APIs", "Adds Google Play services, without the Play Store."),
                _ => ($"Android {version} with Google Play", "Has the Play Store and Google sign-in; some apps reject emulators."),
            };
            if (largePages) description += " Uses 16 KB memory pages, which some older apps do not support.";

            var folder = $"android/system-images/{match.Groups[1].Value}/{flavor}{match.Groups[5].Value}";
            result.Add(new RuntimePackage
            {
                Id = id,
                Version = version,
                Name = name,
                Description = description,
                Revision = string.Join('.', package.Element("revision")?.Elements().Select(e => e.Value) ?? []),
                Url = indexFolder + file,
                Size = size,
                Sha1 = sha1,
                LicenseId = license,
                LicenseIndex = indexFolder + "sys-img2-3.xml",
                ExtractTo = folder,
                InstalledMarker = folder + "/x86_64/system.img",
            });
        }

        // The 16 KB page variant is only offered where there is no ordinary one.
        var ids = result.Select(p => p.Id).ToHashSet();
        result.RemoveAll(p => p.Id.Contains("_ps16k;") && ids.Contains(p.Id.Replace("_ps16k;", ";")));
        return result;
    }

    /// <summary>
    /// The images shipped with NovaDroid plus those Google lists, newest first. Where both know an image,
    /// Google's download details are used and NovaDroid's wording is kept.
    /// </summary>
    internal static List<RuntimePackage> Merge(IEnumerable<RuntimePackage> known, IEnumerable<RuntimePackage> published)
    {
        var result = known.ToDictionary(p => p.Id);
        foreach (var package in published)
        {
            if (result.TryGetValue(package.Id, out var existing))
            {
                package.Name = existing.Name;
                package.Description = existing.Description;
            }

            result[package.Id] = package;
        }

        return result.Values
            .OrderByDescending(p => ApiOf(p.Id))
            .ThenBy(p => p.Id, StringComparer.Ordinal)
            .ToList();
    }

    private static decimal ApiOf(string id)
    {
        var match = PackagePath().Match(id);
        if (!match.Success) return 0;
        var minor = match.Groups[3].Success ? int.Parse(match.Groups[3].Value) : 0;
        return int.Parse(match.Groups[2].Value) + minor / 10m;
    }

    private static string VersionName(int api, int minor)
    {
        var major = api switch
        {
            28 => "9",
            29 => "10",
            30 => "11",
            31 => "12",
            32 => "12L",
            _ => (api - 20).ToString(),    // API 33 is Android 13, and so on.
        };
        return minor > 0 ? $"{major}.{minor}" : major;
    }

    private static Version NeededEngine(XElement package)
    {
        var minimum = package.Element("dependencies")?.Elements("dependency")
            .FirstOrDefault(d => (string?)d.Attribute("path") == "emulator")?.Element("min-revision");
        int Part(string name) => int.TryParse(minimum?.Element(name)?.Value, out var value) ? value : 0;
        return new Version(Part("major"), Part("minor"), Part("micro"));
    }
}
