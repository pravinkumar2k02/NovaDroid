using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Tests;

public class ImageCatalogTests
{
    private const string Folder = "sys-img/google_apis/";
    private static readonly Version Engine = new(37, 3, 10);

    private static string Entry(string api, string tag = "google_apis", string channel = "channel-0",
        string needs = "36", string file = "image.zip", string extra = "") => $"""
        <remotePackage path="system-images;{api};{tag};x86_64" {extra}>
          <revision><major>2</major></revision>
          <uses-license ref="android-sdk-license"/>
          <dependencies><dependency path="emulator"><min-revision><major>{needs}</major></min-revision></dependency></dependencies>
          <channelRef ref="{channel}"/>
          <archives><archive><complete><size>1000</size><checksum type="sha1">{new string('a', 40)}</checksum><url>{file}</url></complete></archive></archives>
        </remotePackage>
        """;

    private static List<RuntimePackage> Parse(params string[] entries) =>
        ImageCatalog.Parse($"<repository>{string.Concat(entries)}</repository>", Folder, Engine);

    [Fact]
    public void ANewReleaseIsListedWithEverythingNeededToInstallIt()
    {
        var image = Assert.Single(Parse(Entry("android-37.0")));
        Assert.Equal("17", image.Version);
        Assert.Equal("Android 17 with Google APIs", image.Name);
        Assert.Equal("sys-img/google_apis/image.zip", image.Url);
        Assert.Equal("sys-img/google_apis/sys-img2-3.xml", image.LicenseIndex);
        Assert.Equal("android/system-images/android-37.0/google_apis/x86_64/system.img", image.InstalledMarker);
    }

    [Theory]
    [InlineData("android-38.0-beta1")]
    [InlineData("android-CANARY")]
    [InlineData("android-36-ext19")]
    [InlineData("android-27")]
    public void BetasPreviewsAndVeryOldVersionsAreLeftOut(string api) => Assert.Empty(Parse(Entry(api)));

    [Fact]
    public void UnusableEntriesAreLeftOut() => Assert.Empty(Parse(
        Entry("android-37.0", channel: "channel-3"),
        Entry("android-36", extra: "obsolete=\"true\""),
        Entry("android-39", needs: "99"),
        Entry("android-35", file: "../../outside.zip")));

    [Fact]
    public void TheLargePageVariantIsOnlyUsedWhenThereIsNoOrdinaryOne()
    {
        var images = Parse(Entry("android-37.0"), Entry("android-37.0", "google_apis_ps16k"), Entry("android-37.1", "google_apis_ps16k"));
        Assert.Equal(["system-images;android-37.0;google_apis;x86_64", "system-images;android-37.1;google_apis_ps16k;x86_64"],
            images.Select(i => i.Id));
        Assert.Equal("17.1", images[1].Version);
    }

    [Fact]
    public void NewVersionsAreAddedNewestFirstAndKnownOnesKeepTheirWording()
    {
        var known = new RuntimePackage { Id = "system-images;android-36;google_apis;x86_64", Name = "Shipped name", Url = "old.zip" };
        var merged = ImageCatalog.Merge([known], Parse(Entry("android-36"), Entry("android-37.0")));
        Assert.Equal(2, merged.Count);
        Assert.Equal("17", merged[0].Version);
        Assert.Equal("Shipped name", merged[1].Name);
        Assert.Equal("sys-img/google_apis/image.zip", merged[1].Url);
    }
}
