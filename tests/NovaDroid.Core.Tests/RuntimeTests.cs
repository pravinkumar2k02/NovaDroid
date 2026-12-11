using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using NovaDroid.Core.Config;
using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Tests;

public class ShippedManifestTests
{
    private static RuntimeManifest Load() =>
        RuntimeManifest.Load(new Paths.PortableLayout(AppContext.BaseDirectory));

    [Fact]
    public void EveryPackageIsPinnedWithASizeAndChecksum()
    {
        var manifest = Load();
        Assert.StartsWith("https://", manifest.RepositoryBase);
        Assert.NotEmpty(manifest.Components);
        Assert.NotEmpty(manifest.Images);
        foreach (var package in manifest.Components.Concat(manifest.Images))
        {
            Assert.False(string.IsNullOrWhiteSpace(package.Name), package.Id);
            Assert.True(package.Size > 0, package.Id);
            Assert.Matches("^[0-9a-f]{40}$", package.Sha1);
            Assert.EndsWith(".zip", package.Url);
            Assert.False(package.Url.StartsWith('/') || package.Url.Contains(".."), package.Id);
            Assert.False(string.IsNullOrEmpty(package.LicenseId), package.Id);
            Assert.EndsWith(".xml", package.LicenseIndex);
            // The marker proves the package unpacked where we said it would.
            Assert.StartsWith(package.ExtractTo + "/", package.InstalledMarker);
            Assert.DoesNotContain("..", package.ExtractTo);
        }
    }

    [Fact]
    public void ImageIdsAreUniqueAndMatchTheDirectoryLayout()
    {
        var images = Load().Images;
        Assert.Equal(images.Count, images.Select(i => i.Id).Distinct().Count());
        foreach (var image in images)
        {
            var parts = image.Id.Split(';');
            Assert.Equal(4, parts.Length);
            Assert.Equal("system-images", parts[0]);
            Assert.Equal($"android/system-images/{parts[1]}/{parts[2]}", image.ExtractTo);
            Assert.Equal($"{image.ExtractTo}/{parts[3]}/system.img", image.InstalledMarker);
            Assert.False(string.IsNullOrEmpty(image.Version), image.Id);
        }
    }

    [Fact]
    public void NothingIsInstalledInAnEmptyFolder()
    {
        using var temp = new TempFolder();
        var manifest = Load();
        var layout = temp.Layout();
        var first = manifest.Images[0];
        Assert.Equal(manifest.Components.Count + 1, manifest.Missing(layout, first.Id).Count);
        Assert.Equal(manifest.Components.Count, manifest.Missing(layout, "system-images;unknown").Count);

        var marker = Path.Combine(layout.Root, first.InstalledMarker);
        Directory.CreateDirectory(Path.GetDirectoryName(marker)!);
        File.WriteAllText(marker, "x");
        Assert.DoesNotContain(manifest.Missing(layout, first.Id), p => p.Id == first.Id);
    }

    [Fact]
    public void AMissingOrEmptyManifestIsExplained()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        Assert.Contains("runtime-manifest.json", Assert.Throws<NovaDroidException>(() => RuntimeManifest.Load(layout)).Message);

        Directory.CreateDirectory(layout.AssetsDir);
        File.WriteAllText(layout.RuntimeManifest, "{}");
        Assert.Throws<NovaDroidException>(() => RuntimeManifest.Load(layout));
    }
}

public class LicenceTests
{
    private const string Repository =
        "<sdk:sdk-repository xmlns:sdk=\"http://schemas.android.com/sdk/android/repo/repository2/03\">" +
        "<license id=\"android-sdk-license\" type=\"text\">\n  Terms and conditions.\n</license>" +
        "<license id=\"other\" type=\"text\">Other terms</license></sdk:sdk-repository>";

    [Fact]
    public void TheLicenceTextIsTakenFromGoogle()
    {
        var license = RuntimeInstaller.ParseLicense(Repository, "android-sdk-license");
        Assert.Equal("android-sdk-license", license.Id);
        Assert.Equal("Terms and conditions.", license.Text);
        Assert.Throws<NovaDroidException>(() => RuntimeInstaller.ParseLicense(Repository, "missing"));
    }

    [Fact]
    public void AcceptanceIsTiedToTheExactText()
    {
        var settings = new AppSettings();
        var license = new LicenseText("android-sdk-license", "version one");
        Assert.False(RuntimeInstaller.IsAccepted(settings, license));

        RuntimeInstaller.Accept(settings, license);
        RuntimeInstaller.Accept(settings, license);
        Assert.True(RuntimeInstaller.IsAccepted(settings, license));
        Assert.Single(settings.AcceptedLicenses);
        Assert.InRange(settings.AcceptedLicenses[0].AcceptedAt, DateTimeOffset.Now.AddMinutes(-1), DateTimeOffset.Now.AddMinutes(1));

        // Google changing the terms means the user is asked again.
        Assert.False(RuntimeInstaller.IsAccepted(settings, license with { Text = "version two" }));
    }
}

public class RuntimeInstallerTests
{
    private const string ToolPath = "tool/tool.exe";

    private sealed class FakeGoogle : HttpMessageHandler
    {
        public Dictionary<string, byte[]> Files { get; } = [];
        public List<(string Path, RangeHeaderValue? Range)> Requests { get; } = [];
        public int Count => Requests.Count;

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Requests.Add((request.RequestUri!.AbsolutePath, request.Headers.Range));
            if (!Files.TryGetValue(request.RequestUri.AbsolutePath, out var bytes))
                return Task.FromResult(new HttpResponseMessage(HttpStatusCode.NotFound));

            var from = request.Headers.Range?.Ranges.FirstOrDefault()?.From;
            if (from is null) return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(bytes) });
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.PartialContent) { Content = new ByteArrayContent(bytes[(int)from..]) });
        }
    }

    private sealed record Setup(Paths.PortableLayout Layout, RuntimeManifest Manifest, FakeGoogle Google, RuntimePackage Package,
        RuntimeInstaller Installer, AppSettings Settings, IReadOnlyList<LicenseText> Licenses, byte[] Archive);

    private static Setup Prepare(TempFolder temp, string? wrongSha1 = null, bool accept = true)
    {
        var layout = temp.Layout();
        var archive = Fakes.Zip((ToolPath, "tool"u8.ToArray()), ("tool/readme.txt", "hello"u8.ToArray()));
        var package = new RuntimePackage
        {
            Id = "tool", Name = "Test tool", Url = "tool.zip", Size = archive.Length,
            Sha1 = wrongSha1 ?? Convert.ToHexString(SHA1.HashData(archive)).ToLowerInvariant(),
            LicenseId = "lic", LicenseIndex = "lic.xml", ExtractTo = "runtime", InstalledMarker = "runtime/" + ToolPath,
        };
        var manifest = new RuntimeManifest { RepositoryBase = "https://example.test/repo/", Components = [package], Images = [] };
        var google = new FakeGoogle();
        google.Files["/repo/tool.zip"] = archive;
        google.Files["/repo/lic.xml"] = Fakes.Text("<repo><license id=\"lic\">Test terms</license></repo>");
        var installer = new RuntimeInstaller(layout, manifest, new HttpClient(google));
        var license = new LicenseText("lic", "Test terms");
        var settings = new AppSettings();
        if (accept) RuntimeInstaller.Accept(settings, license);
        return new Setup(layout, manifest, google, package, installer, settings, [license], archive);
    }

    [Fact]
    public async Task LicenceTextIsFetchedBeforeAnythingIsDownloaded()
    {
        using var temp = new TempFolder();
        var s = Prepare(temp);
        var licenses = await s.Installer.FetchLicensesAsync([s.Package], CancellationToken.None);
        Assert.Equal("Test terms", Assert.Single(licenses).Text);
        Assert.DoesNotContain(s.Google.Requests, r => r.Path.EndsWith(".zip"));
    }

    [Fact]
    public async Task InstallDownloadsVerifiesAndUnpacks()
    {
        using var temp = new TempFolder();
        var s = Prepare(temp);
        var stages = new List<InstallStage>();
        var progress = new Progress<InstallProgress>(p => { lock (stages) stages.Add(p.Stage); });

        await s.Installer.InstallAsync([s.Package], s.Settings, s.Licenses, progress, CancellationToken.None);
        await Task.Delay(100);

        Assert.True(s.Package.IsInstalled(s.Layout));
        Assert.Equal("tool", File.ReadAllText(Path.Combine(s.Layout.RuntimeDir, "tool", "tool.exe")));
        Assert.Empty(Directory.GetFiles(s.Layout.DownloadsDir));          // the archive is not kept
        Assert.False(Directory.Exists(Path.Combine(s.Layout.Root, "runtime.staging")));
        lock (stages) Assert.Contains(InstallStage.Done, stages);
    }

    [Fact]
    public async Task ACorruptDownloadIsRejectedAndRemoved()
    {
        using var temp = new TempFolder();
        var s = Prepare(temp, wrongSha1: new string('a', 40));
        var error = await Assert.ThrowsAsync<NovaDroidException>(() =>
            s.Installer.InstallAsync([s.Package], s.Settings, s.Licenses, null, CancellationToken.None));
        Assert.Contains("damaged", error.Message);
        Assert.False(s.Package.IsInstalled(s.Layout));
        Assert.Empty(Directory.GetFiles(s.Layout.DownloadsDir));
    }

    [Fact]
    public async Task NothingIsDownloadedWithoutAcceptedLicence()
    {
        using var temp = new TempFolder();
        var s = Prepare(temp, accept: false);
        await Assert.ThrowsAsync<NovaDroidException>(() =>
            s.Installer.InstallAsync([s.Package], s.Settings, s.Licenses, null, CancellationToken.None));
        await Assert.ThrowsAsync<NovaDroidException>(() =>
            s.Installer.InstallAsync([s.Package], s.Settings, [], null, CancellationToken.None));
        Assert.Equal(0, s.Google.Count);
    }

    [Fact]
    public async Task AnInterruptedDownloadContinuesWhereItStopped()
    {
        using var temp = new TempFolder();
        var s = Prepare(temp);
        Directory.CreateDirectory(s.Layout.DownloadsDir);
        var half = s.Archive.Length / 2;
        File.WriteAllBytes(Path.Combine(s.Layout.DownloadsDir, "tool.zip.part"), s.Archive[..half]);

        await s.Installer.InstallAsync([s.Package], s.Settings, s.Licenses, null, CancellationToken.None);

        var request = Assert.Single(s.Google.Requests, r => r.Path.EndsWith(".zip"));
        Assert.Equal(half, request.Range?.Ranges.First().From);
        Assert.True(s.Package.IsInstalled(s.Layout));
    }

    [Fact]
    public void ArchivesCannotWriteOutsideTheirFolder()
    {
        using var temp = new TempFolder();
        var archive = temp.Combine("evil.zip");
        File.WriteAllBytes(archive, Fakes.Zip(("fine.txt", [1]), ("../escaped.txt", [2])));
        var destination = temp.Combine("out", "runtime");

        Assert.Throws<NovaDroidException>(() => RuntimeInstaller.Extract(archive, destination, null, CancellationToken.None));
        Assert.False(File.Exists(temp.Combine("out", "escaped.txt")));
        Assert.False(File.Exists(temp.Combine("escaped.txt")));
        Assert.False(File.Exists(Path.Combine(destination, "fine.txt")));   // nothing half-installed
    }

    [Fact]
    public void ExtractionReplacesEachTopLevelItemAndKeepsOtherFiles()
    {
        using var temp = new TempFolder();
        var destination = temp.Combine("runtime");
        Directory.CreateDirectory(Path.Combine(destination, "tool"));
        File.WriteAllText(Path.Combine(destination, "tool", "old.txt"), "old");
        File.WriteAllText(Path.Combine(destination, "other.txt"), "keep");
        var archive = temp.Combine("new.zip");
        File.WriteAllBytes(archive, Fakes.Zip(("tool/new.txt", "new"u8.ToArray())));

        RuntimeInstaller.Extract(archive, destination, null, CancellationToken.None);

        Assert.True(File.Exists(Path.Combine(destination, "tool", "new.txt")));
        Assert.False(File.Exists(Path.Combine(destination, "tool", "old.txt")));
        Assert.Equal("keep", File.ReadAllText(Path.Combine(destination, "other.txt")));
        Assert.False(Directory.Exists(destination + ".staging"));
    }

    [Fact]
    public void DiskSpaceEstimateCoversUnpacking() =>
        Assert.Equal(4_000, RuntimeInstaller.RequiredDiskBytes([new RuntimePackage { Size = 1_000 }]));

    [Fact]
    public void SystemImagesAreFoundByTheirFolders()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        var folder = Path.Combine(layout.SystemImagesDir, "android-36", "google_apis_playstore", "x86_64");
        Directory.CreateDirectory(folder);
        File.WriteAllText(Path.Combine(folder, "system.img"), "");
        File.WriteAllText(Path.Combine(folder, "build.prop"),
            "# comment\nro.system.build.version.sdk=36\nro.system.build.version.release=16\nro.system.product.cpu.abilist=x86_64,arm64-v8a,x86\n");
        Directory.CreateDirectory(Path.Combine(layout.SystemImagesDir, "android-35", "default", "x86_64"));   // no system.img

        var image = Assert.Single(SystemImage.Scan(layout));
        Assert.Equal("system-images;android-36;google_apis_playstore;x86_64", image.Id);
        Assert.Equal(36, image.ApiLevel);
        Assert.Equal(["x86_64", "arm64-v8a", "x86"], image.Abis);
        Assert.True(image.HasPlayStore);
        Assert.Equal("Android 16 · Google Play", image.DisplayName);
        Assert.Equal(@"system-images\android-36\google_apis_playstore\x86_64\", image.SysDir);
    }

    [Fact]
    public void ImagesWithoutBuildPropFallBackToTheirFolderName()
    {
        using var temp = new TempFolder();
        var layout = temp.Layout();
        var folder = Path.Combine(layout.SystemImagesDir, "android-34", "default", "x86_64");
        Directory.CreateDirectory(folder);
        File.WriteAllText(Path.Combine(folder, "system.img"), "");

        var image = Assert.Single(SystemImage.Scan(layout));
        Assert.Equal((34, "34", false), (image.ApiLevel, image.AndroidRelease, image.HasPlayStore));
        Assert.Equal(["x86_64"], image.Abis);
        Assert.Empty(SystemImage.Scan(new Paths.PortableLayout(temp.Combine("nothing"))));
    }
}
