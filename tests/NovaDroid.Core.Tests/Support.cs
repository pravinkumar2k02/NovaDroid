using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Text;
using NovaDroid.Core.Config;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Tests;

/// <summary>A scratch folder that disappears with the test.</summary>
internal sealed class TempFolder : IDisposable
{
    public TempFolder()
    {
        Root = Path.Combine(Path.GetTempPath(), "novadroid-tests-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(Root);
    }

    public string Root { get; }

    public string Combine(params string[] parts) => Path.Combine([Root, .. parts]);

    public PortableLayout Layout() => new(Combine("NovaDroidPortable"));

    public void Dispose()
    {
        try { Directory.Delete(Root, recursive: true); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }
}

internal static class Fakes
{
    public static HostInfo Host(int threads = 12, long ramMb = 16384, long freeMb = 8000, string[]? gpus = null,
        bool battery = false, Architecture architecture = Architecture.X64, VirtualizationState virtualization = VirtualizationState.Available) =>
        new("Test CPU", threads, ramMb, freeMb, gpus ?? ["Intel(R) Graphics"], "Windows 11 (build 26200)", architecture,
            virtualization, 100, battery);

    public static InstanceConfig Instance(Action<InstanceConfig>? change = null)
    {
        var instance = new InstanceConfig { Id = "nova1", Name = "Test", ImageId = "system-images;android-36;default;x86_64" };
        change?.Invoke(instance);
        return instance;
    }

    public static SystemImage Image(string tag = "default") =>
        new($"system-images;android-36;{tag};x86_64", "android-36", tag, "x86_64", 36, ["x86_64"], "16");

    public static byte[] Zip(params (string Name, byte[] Content)[] entries)
    {
        using var stream = new MemoryStream();
        using (var zip = new ZipArchive(stream, ZipArchiveMode.Create, leaveOpen: true))
        {
            foreach (var (name, content) in entries)
            {
                using var entry = zip.CreateEntry(name).Open();
                entry.Write(content);
            }
        }

        return stream.ToArray();
    }

    public static byte[] Text(string text) => Encoding.UTF8.GetBytes(text);
}

/// <summary>Builds the compiled-XML manifest format that Android uses inside APK files.</summary>
internal static class Axml
{
    private const uint NoString = 0xFFFFFFFF;

    public static byte[] Manifest(string package, string versionName = "1.0", int versionCode = 1, int minSdk = 21, string? split = null)
    {
        // Attribute names that carry resource ids come first, as the Android build tools write them.
        var strings = new List<string> { "minSdkVersion", "versionCode", "versionName", "package", "manifest", "uses-sdk", package, versionName };
        var splitName = -1;
        var splitValue = -1;
        if (split is not null)
        {
            splitName = strings.Count;
            strings.Add("split");
            splitValue = strings.Count;
            strings.Add(split);
        }

        var body = new MemoryStream();
        body.Write(StringPool(strings));
        body.Write(ResourceMap(0x0101020c, 0x0101021b, 0x0101021c));

        var manifestAttributes = new List<(int Name, uint Raw, byte Type, uint Value)>
        {
            (3, 6, 0x03, 6),
            (1, NoString, 0x10, (uint)versionCode),
            (2, 7, 0x03, 7),
        };
        if (split is not null) manifestAttributes.Add((splitName, (uint)splitValue, 0x03, (uint)splitValue));

        body.Write(StartElement(4, manifestAttributes));
        body.Write(StartElement(5, [(0, NoString, 0x10, (uint)minSdk)]));
        body.Write(EndElement(5));
        body.Write(EndElement(4));

        var content = body.ToArray();
        var file = new MemoryStream();
        var writer = new BinaryWriter(file);
        writer.Write((ushort)0x0003);
        writer.Write((ushort)8);
        writer.Write(8 + content.Length);
        writer.Write(content);
        return file.ToArray();
    }

    public static byte[] Apk(string package, int minSdk = 21, string[]? libraryAbis = null, string? split = null, int padding = 0)
    {
        var entries = new List<(string, byte[])> { ("AndroidManifest.xml", Manifest(package, minSdk: minSdk, split: split)) };
        foreach (var abi in libraryAbis ?? []) entries.Add(($"lib/{abi}/libnative.so", [1, 2, 3]));
        if (padding > 0) entries.Add(("assets/pad.bin", new byte[padding]));
        return Fakes.Zip([.. entries]);
    }

    private static byte[] StringPool(List<string> strings)
    {
        var data = new MemoryStream();
        var offsets = new List<int>();
        foreach (var text in strings)
        {
            offsets.Add((int)data.Length);
            data.Write(BitConverter.GetBytes((ushort)text.Length));
            data.Write(Encoding.Unicode.GetBytes(text));
            data.Write(new byte[2]);
        }

        while (data.Length % 4 != 0) data.WriteByte(0);

        const int headerSize = 28;
        var stringsStart = headerSize + 4 * strings.Count;
        var chunk = new MemoryStream();
        var writer = new BinaryWriter(chunk);
        writer.Write((ushort)0x0001);
        writer.Write((ushort)headerSize);
        writer.Write(stringsStart + (int)data.Length);
        writer.Write(strings.Count);
        writer.Write(0);            // styles
        writer.Write(0);            // flags: UTF-16
        writer.Write(stringsStart);
        writer.Write(0);            // styles start
        foreach (var offset in offsets) writer.Write(offset);
        writer.Write(data.ToArray());
        return chunk.ToArray();
    }

    private static byte[] ResourceMap(params uint[] ids)
    {
        var chunk = new MemoryStream();
        var writer = new BinaryWriter(chunk);
        writer.Write((ushort)0x0180);
        writer.Write((ushort)8);
        writer.Write(8 + 4 * ids.Length);
        foreach (var id in ids) writer.Write(id);
        return chunk.ToArray();
    }

    private static byte[] StartElement(int name, List<(int Name, uint Raw, byte Type, uint Value)> attributes)
    {
        var chunk = new MemoryStream();
        var writer = new BinaryWriter(chunk);
        writer.Write((ushort)0x0102);
        writer.Write((ushort)16);
        writer.Write(36 + 20 * attributes.Count);
        writer.Write(1);            // line number
        writer.Write(-1);           // comment
        writer.Write(-1);           // namespace
        writer.Write(name);
        writer.Write((ushort)20);   // attributes start
        writer.Write((ushort)20);   // attribute size
        writer.Write((ushort)attributes.Count);
        writer.Write((ushort)0);
        writer.Write((ushort)0);
        writer.Write((ushort)0);
        foreach (var attribute in attributes)
        {
            writer.Write(-1);
            writer.Write(attribute.Name);
            writer.Write(attribute.Raw);
            writer.Write((ushort)8);
            writer.Write((byte)0);
            writer.Write(attribute.Type);
            writer.Write(attribute.Value);
        }

        return chunk.ToArray();
    }

    private static byte[] EndElement(int name)
    {
        var chunk = new MemoryStream();
        var writer = new BinaryWriter(chunk);
        writer.Write((ushort)0x0103);
        writer.Write((ushort)16);
        writer.Write(24);
        writer.Write(1);
        writer.Write(-1);
        writer.Write(-1);
        writer.Write(name);
        return chunk.ToArray();
    }
}
