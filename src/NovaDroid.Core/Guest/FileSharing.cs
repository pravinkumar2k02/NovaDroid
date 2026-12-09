namespace NovaDroid.Core.Guest;

public sealed record RemoteEntry(string Name, string Path, bool IsDirectory, long Size, DateTimeOffset Modified);

/// <summary>Moves files between Windows and Android's shared storage. Only /sdcard is reachable from here.</summary>
public sealed class FileSharing(AdbClient adb)
{
    public const string SharedRoot = "/sdcard";
    public const string DefaultFolder = "/sdcard/Download";

    internal static string Normalize(string remotePath)
    {
        var parts = new List<string>();
        foreach (var part in remotePath.Split('/', StringSplitOptions.RemoveEmptyEntries))
        {
            if (part == ".") continue;
            if (part == "..")
            {
                if (parts.Count > 0) parts.RemoveAt(parts.Count - 1);
                continue;
            }

            parts.Add(part);
        }

        var result = "/" + string.Join('/', parts);
        return result == SharedRoot || result.StartsWith(SharedRoot + "/", StringComparison.Ordinal) ? result : SharedRoot;
    }

    public async Task<IReadOnlyList<RemoteEntry>> ListAsync(string folder, CancellationToken ct = default)
    {
        folder = Normalize(folder);
        // The glob stays outside the quotes so the shell expands it; the folder itself stays quoted.
        var command = $"cd {AdbClient.Quote(folder)} && for f in * .[!.]*; do [ -e \"$f\" ] && stat -c '%F|%s|%Y|%n' \"$f\"; done; true";
        var result = await adb.ShellAsync(command, ct: ct).ConfigureAwait(false);
        if (!result.Succeeded) throw new NovaDroidException($"The Android folder {folder} could not be opened.", result.Combined.Trim());
        return ParseListing(result.Output, folder);
    }

    internal static IReadOnlyList<RemoteEntry> ParseListing(string output, string folder)
    {
        var entries = new List<RemoteEntry>();
        foreach (var line in output.Split('\n'))
        {
            var parts = line.TrimEnd('\r').Split('|', 4);
            if (parts.Length != 4 || !long.TryParse(parts[1], out var size) || !long.TryParse(parts[2], out var seconds)) continue;
            entries.Add(new RemoteEntry(parts[3], $"{folder}/{parts[3]}", parts[0] == "directory", size,
                DateTimeOffset.FromUnixTimeSeconds(seconds)));
        }

        return entries.OrderByDescending(e => e.IsDirectory).ThenBy(e => e.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    public async Task SendAsync(IReadOnlyList<string> localPaths, string folder = DefaultFolder, CancellationToken ct = default)
    {
        folder = Normalize(folder);
        foreach (var path in localPaths)
        {
            var result = await adb.RunAsync(["push", path, folder + "/"], TimeSpan.FromMinutes(30), ct).ConfigureAwait(false);
            if (!result.Succeeded)
                throw new NovaDroidException($"'{Path.GetFileName(path)}' could not be copied to Android.", result.Combined.Trim());
        }
    }

    public async Task ReceiveAsync(string remotePath, string localFolder, CancellationToken ct = default)
    {
        var source = Normalize(remotePath);
        Directory.CreateDirectory(localFolder);
        var result = await adb.RunAsync(["pull", source, localFolder], TimeSpan.FromMinutes(30), ct).ConfigureAwait(false);
        if (!result.Succeeded) throw new NovaDroidException($"{source} could not be copied from Android.", result.Combined.Trim());
    }
}
