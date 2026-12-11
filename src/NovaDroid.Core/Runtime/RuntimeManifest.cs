using NovaDroid.Core.Config;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Runtime;

public sealed class RuntimePackage
{
    public string Id { get; set; } = "";
    /// <summary>Android version of a system image, for example "11" or "12L". Empty for tools.</summary>
    public string Version { get; set; } = "";
    public string Name { get; set; } = "";
    public string Description { get; set; } = "";
    public string Revision { get; set; } = "";
    public string Url { get; set; } = "";
    public long Size { get; set; }
    public string Sha1 { get; set; } = "";
    public string LicenseId { get; set; } = "";
    public string LicenseIndex { get; set; } = "";
    public string ExtractTo { get; set; } = "";
    public string InstalledMarker { get; set; } = "";

    public bool IsInstalled(PortableLayout layout) => File.Exists(Path.Combine(layout.Root, InstalledMarker));
}

public sealed class RuntimeManifest
{
    public string RepositoryBase { get; set; } = "";
    public List<RuntimePackage> Components { get; set; } = [];
    public List<RuntimePackage> Images { get; set; } = [];

    /// <summary>Adds images Google has published since this release of NovaDroid.</summary>
    public void Add(IEnumerable<RuntimePackage> published) => Images = ImageCatalog.Merge(Images, published);

    /// <summary>Version of the emulator engine this release installs.</summary>
    public Version EngineVersion =>
        Version.TryParse(Components.FirstOrDefault(c => c.Id == "emulator")?.Revision, out var version) ? version : new Version(0, 0);

    public static RuntimeManifest Load(PortableLayout layout)
    {
        var manifest = ConfigStore.Load<RuntimeManifest>(layout.RuntimeManifest);
        if (manifest is { Components.Count: > 0, Images.Count: > 0, RepositoryBase.Length: > 0 }) return manifest;
        throw new NovaDroidException(
            "assets\\runtime-manifest.json is missing or damaged.",
            "Unzip the NovaDroid download again so the assets folder is complete.");
    }

    /// <summary>Packages still to be fetched before the given image can run.</summary>
    public IReadOnlyList<RuntimePackage> Missing(PortableLayout layout, string imageId)
    {
        var wanted = Components.ToList();
        var image = Images.FirstOrDefault(i => i.Id == imageId);
        if (image is not null) wanted.Add(image);
        return wanted.Where(p => !p.IsInstalled(layout)).ToList();
    }
}
