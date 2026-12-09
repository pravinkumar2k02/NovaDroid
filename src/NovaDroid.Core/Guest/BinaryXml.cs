using System.Buffers.Binary;
using System.Text;

namespace NovaDroid.Core.Guest;

public sealed record XmlElement(string Name, int Depth, IReadOnlyDictionary<string, string> Attributes);

/// <summary>
/// A bounds-checked reader for Android's compiled XML, enough to inspect AndroidManifest.xml before
/// installing. Input is untrusted, so every offset is validated.
/// </summary>
public static class BinaryXml
{
    private const int XmlChunk = 0x0003;
    private const int StringPoolChunk = 0x0001;
    private const int ResourceMapChunk = 0x0180;
    private const int StartElementChunk = 0x0102;
    private const int EndElementChunk = 0x0103;
    private const int MaxStrings = 200_000;

    // Attribute names can be stripped from the string pool; the resource id still identifies them.
    private static readonly Dictionary<uint, string> KnownAttributes = new()
    {
        [0x01010001] = "label",
        [0x01010003] = "name",
        [0x0101020c] = "minSdkVersion",
        [0x0101021b] = "versionCode",
        [0x0101021c] = "versionName",
        [0x01010270] = "targetSdkVersion",
    };

    public static IReadOnlyList<XmlElement> Parse(byte[] data)
    {
        try
        {
            return ParseCore(data);
        }
        catch (Exception ex) when (ex is ArgumentException or IndexOutOfRangeException or OverflowException)
        {
            throw new InvalidDataException("The compiled XML is malformed.", ex);
        }
    }

    private static List<XmlElement> ParseCore(byte[] data)
    {
        if (data.Length < 8 || U16(data, 0) != XmlChunk) throw new InvalidDataException("Not compiled Android XML.");
        var elements = new List<XmlElement>();
        var strings = Array.Empty<string>();
        var resourceIds = Array.Empty<uint>();
        var depth = 0;
        var position = (int)U16(data, 2);

        while (position + 8 <= data.Length)
        {
            var type = U16(data, position);
            var headerSize = U16(data, position + 2);
            var size = checked((int)U32(data, position + 4));
            if (size < 8 || headerSize < 8 || headerSize > size || position + size > data.Length)
                throw new InvalidDataException("A chunk has an impossible size.");

            switch (type)
            {
                case StringPoolChunk:
                    strings = ReadStringPool(data.AsSpan(position, size));
                    break;
                case ResourceMapChunk:
                    resourceIds = new uint[(size - headerSize) / 4];
                    for (var i = 0; i < resourceIds.Length; i++)
                        resourceIds[i] = U32(data, position + headerSize + i * 4);
                    break;
                case StartElementChunk:
                    depth++;
                    elements.Add(ReadElement(data.AsSpan(position, size), headerSize, strings, resourceIds, depth));
                    break;
                case EndElementChunk:
                    depth--;
                    break;
            }

            position += size;
        }

        return elements;
    }

    private static XmlElement ReadElement(ReadOnlySpan<byte> chunk, int headerSize, string[] strings, uint[] resourceIds, int depth)
    {
        var body = chunk[headerSize..];
        var name = Lookup(strings, U32(body, 4));
        var attributeStart = U16(body, 8);
        var attributeSize = U16(body, 10);
        var count = U16(body, 12);
        var attributes = new Dictionary<string, string>(StringComparer.Ordinal);

        for (var i = 0; i < count; i++)
        {
            var attribute = body.Slice(attributeStart + i * attributeSize, 20);
            var nameIndex = U32(attribute, 4);
            var key = Lookup(strings, nameIndex);
            if (nameIndex < resourceIds.Length && KnownAttributes.TryGetValue(resourceIds[nameIndex], out var known))
                key = known;

            var raw = U32(attribute, 8);
            var dataType = attribute[15];
            var value = U32(attribute, 16);
            var text = raw != uint.MaxValue
                ? Lookup(strings, raw)
                : dataType switch
                {
                    0x03 => Lookup(strings, value),          // string
                    0x12 => value != 0 ? "true" : "false",   // boolean
                    0x01 or 0x02 => $"@0x{value:x8}",        // resource reference
                    _ => ((int)value).ToString(),
                };
            attributes[key] = text;
        }

        return new XmlElement(name, depth, attributes);
    }

    private static string[] ReadStringPool(ReadOnlySpan<byte> chunk)
    {
        var headerSize = U16(chunk, 2);
        var count = checked((int)U32(chunk, 8));
        if (count < 0 || count > MaxStrings) throw new InvalidDataException("Too many strings.");
        var utf8 = (U32(chunk, 16) & 0x100) != 0;
        var stringsStart = checked((int)U32(chunk, 20));
        var result = new string[count];

        for (var i = 0; i < count; i++)
        {
            var offset = stringsStart + checked((int)U32(chunk, headerSize + i * 4));
            if (utf8)
            {
                // UTF-16 length, then UTF-8 length, each one or two bytes.
                offset += (chunk[offset] & 0x80) != 0 ? 2 : 1;
                int length = chunk[offset++];
                if ((length & 0x80) != 0) length = ((length & 0x7f) << 8) | chunk[offset++];
                result[i] = Encoding.UTF8.GetString(chunk.Slice(offset, length));
            }
            else
            {
                int length = U16(chunk, offset);
                offset += 2;
                if ((length & 0x8000) != 0)
                {
                    length = ((length & 0x7fff) << 16) | U16(chunk, offset);
                    offset += 2;
                }

                result[i] = Encoding.Unicode.GetString(chunk.Slice(offset, checked(length * 2)));
            }
        }

        return result;
    }

    private static string Lookup(string[] strings, uint index) => index < strings.Length ? strings[index] : "";
    private static ushort U16(ReadOnlySpan<byte> data, int offset) => BinaryPrimitives.ReadUInt16LittleEndian(data[offset..]);
    private static uint U32(ReadOnlySpan<byte> data, int offset) => BinaryPrimitives.ReadUInt32LittleEndian(data[offset..]);
}
