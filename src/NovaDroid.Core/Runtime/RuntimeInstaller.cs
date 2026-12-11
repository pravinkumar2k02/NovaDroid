using System.IO.Compression;
using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Xml.Linq;
using NovaDroid.Core.Config;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Runtime;

public sealed record LicenseText(string Id, string Text)
{
    public string Sha256 => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(Text))).ToLowerInvariant();
}

public enum InstallStage { Downloading, Verifying, Extracting, Done }

public sealed record InstallProgress(RuntimePackage Package, InstallStage Stage, long Completed, long Total, int Index, int Count);

/// <summary>
/// The compliant first-run acquisition: show Google's licence, then download each package from
/// Google over HTTPS, check it against the published checksum and unpack it inside the portable folder.
/// </summary>
public sealed class RuntimeInstaller(PortableLayout layout, RuntimeManifest manifest, HttpClient? httpClient = null)
{
    private readonly HttpClient _http = httpClient ?? CreateClient();

    private static HttpClient CreateClient()
    {
        var client = new HttpClient(new SocketsHttpHandler { AutomaticDecompression = DecompressionMethods.None })
        {
            Timeout = Timeout.InfiniteTimeSpan,
        };
        client.DefaultRequestHeaders.UserAgent.Add(new ProductInfoHeaderValue("NovaDroid", "0.1"));
        return client;
    }

    private Uri Resolve(string relative) => new(new Uri(manifest.RepositoryBase), relative);

    public async Task<IReadOnlyList<LicenseText>> FetchLicensesAsync(IEnumerable<RuntimePackage> packages, CancellationToken ct)
    {
        var result = new Dictionary<string, LicenseText>();
        foreach (var group in packages.GroupBy(p => p.LicenseIndex))
        {
            string xml;
            try
            {
                xml = await GetIndexAsync(group.Key, ct).ConfigureAwait(false);
            }
            catch (Exception ex) when (IsTransient(ex, ct))
            {
                throw new NovaDroidException(
                    "Google's download server could not be reached, so the licence cannot be shown.",
                    "Check the internet connection (and any proxy or firewall) and try again.", ex);
            }

            foreach (var id in group.Select(p => p.LicenseId).Distinct())
                result.TryAdd(id, ParseLicense(xml, id));
        }

        return result.Values.ToList();
    }

    /// <summary>Asks Google which released Android images exist that this engine can run.</summary>
    public async Task<IReadOnlyList<RuntimePackage>> FetchImagesAsync(CancellationToken ct)
    {
        var result = new List<RuntimePackage>();
        foreach (var folder in ImageCatalog.IndexFolders)
        {
            try
            {
                var xml = await GetIndexAsync(folder + "sys-img2-3.xml", ct).ConfigureAwait(false);
                result.AddRange(ImageCatalog.Parse(xml, folder, manifest.EngineVersion));
            }
            catch (Exception ex) when (IsTransient(ex, ct) || ex is System.Xml.XmlException)
            {
                throw new NovaDroidException(
                    "Google's list of Android versions could not be read.",
                    "Check the internet connection and try again.", ex);
            }
        }

        return result;
    }

    private Task<string> GetIndexAsync(string relative, CancellationToken ct) =>
        WithRetriesAsync($"index {relative}", async () =>
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(TimeSpan.FromSeconds(45));
            return await _http.GetStringAsync(Resolve(relative), timeout.Token).ConfigureAwait(false);
        }, ct);

    internal static LicenseText ParseLicense(string repositoryXml, string licenseId)
    {
        var element = XDocument.Parse(repositoryXml).Root?
            .Elements("license").FirstOrDefault(e => (string?)e.Attribute("id") == licenseId);
        return element is null
            ? throw new NovaDroidException($"Google's repository no longer lists the licence '{licenseId}'.", "A newer NovaDroid release may be needed.")
            : new LicenseText(licenseId, element.Value.Trim());
    }

    public static bool IsAccepted(AppSettings settings, LicenseText license) =>
        settings.AcceptedLicenses.Any(a => a.LicenseId == license.Id && a.TextSha256 == license.Sha256);

    public static void Accept(AppSettings settings, LicenseText license)
    {
        if (IsAccepted(settings, license)) return;
        settings.AcceptedLicenses.Add(new LicenseAcceptance
        {
            LicenseId = license.Id,
            TextSha256 = license.Sha256,
            AcceptedAt = DateTimeOffset.Now,
        });
    }

    public static long RequiredDiskBytes(IEnumerable<RuntimePackage> packages) =>
        // Download plus unpacked size; system images expand to roughly three times the archive.
        packages.Sum(p => p.Size * 4);

    /// <summary>Downloads and unpacks. Licences must have been accepted by the caller's user first.</summary>
    public async Task InstallAsync(
        IReadOnlyList<RuntimePackage> packages,
        AppSettings settings,
        IReadOnlyList<LicenseText> licenses,
        IProgress<InstallProgress>? progress,
        CancellationToken ct)
    {
        foreach (var license in licenses.Where(l => packages.Any(p => p.LicenseId == l.Id)))
            if (!IsAccepted(settings, license))
                throw new NovaDroidException("The licence has not been accepted.");
        if (packages.Any(p => licenses.All(l => l.Id != p.LicenseId)))
            throw new NovaDroidException("The licence has not been accepted.");

        layout.EnsureDirectories();
        var free = new DriveInfo(Path.GetPathRoot(layout.Root)!).AvailableFreeSpace;
        var needed = RequiredDiskBytes(packages);
        if (free < needed)
            throw new NovaDroidException(
                $"About {needed / 1e9:0.0} GB of free space is needed but only {free / 1e9:0.0} GB is available.",
                "Free some space or move the NovaDroid folder to a larger drive.");

        for (var i = 0; i < packages.Count; i++)
        {
            var package = packages[i];
            var index = i;
            void Report(InstallStage stage, long done, long total) =>
                progress?.Report(new InstallProgress(package, stage, done, total, index, packages.Count));

            var archive = Path.Combine(layout.DownloadsDir, Path.GetFileName(package.Url));
            await DownloadAsync(Resolve(package.Url), archive, package, (d, t) => Report(InstallStage.Downloading, d, t), ct).ConfigureAwait(false);

            Report(InstallStage.Verifying, 0, package.Size);
            var actual = await Sha1Async(archive, ct).ConfigureAwait(false);
            if (!actual.Equals(package.Sha1, StringComparison.OrdinalIgnoreCase))
            {
                File.Delete(archive);
                throw new NovaDroidException(
                    $"The download of {package.Name} is damaged (checksum mismatch).",
                    "Try again. If it keeps failing, a proxy or security product may be altering downloads.");
            }

            var destination = Path.Combine(layout.Root, package.ExtractTo);
            await Task.Run(() => Extract(archive, destination, (d, t) => Report(InstallStage.Extracting, d, t), ct), ct).ConfigureAwait(false);
            File.Delete(archive);

            if (!package.IsInstalled(layout))
                throw new NovaDroidException($"{package.Name} unpacked but {package.InstalledMarker} is missing.");
            Report(InstallStage.Done, package.Size, package.Size);
            Log.Info("runtime", $"Installed {package.Id} revision {package.Revision}");
        }
    }

    private static bool IsTransient(Exception ex, CancellationToken ct) =>
        ex is HttpRequestException or IOException || (ex is OperationCanceledException && !ct.IsCancellationRequested);

    /// <summary>Dropped connections are common behind VPNs and proxies; try a few times before giving up.</summary>
    private static async Task<T> WithRetriesAsync<T>(string what, Func<Task<T>> action, CancellationToken ct, int attempts = 4)
    {
        for (var attempt = 1; ; attempt++)
        {
            try
            {
                return await action().ConfigureAwait(false);
            }
            catch (Exception ex) when (attempt < attempts && IsTransient(ex, ct))
            {
                Log.Warn("runtime", $"{what} failed (attempt {attempt} of {attempts}): {ex.GetBaseException().Message}");
                await Task.Delay(TimeSpan.FromSeconds(2 * attempt), ct).ConfigureAwait(false);
            }
        }
    }

    private async Task DownloadAsync(Uri url, string target, RuntimePackage package, Action<long, long> progress, CancellationToken ct)
    {
        try
        {
            await WithRetriesAsync($"download of {package.Id}", async () =>
            {
                await DownloadOnceAsync(url, target, package, progress, ct).ConfigureAwait(false);
                return true;
            }, ct, attempts: 6).ConfigureAwait(false);
        }
        catch (Exception ex) when (IsTransient(ex, ct))
        {
            throw new NovaDroidException(
                $"The download of {package.Name} was interrupted.",
                "Try again; NovaDroid continues from where it stopped.", ex);
        }
    }

    private async Task DownloadOnceAsync(Uri url, string target, RuntimePackage package, Action<long, long> progress, CancellationToken ct)
    {
        if (File.Exists(target) && new FileInfo(target).Length == package.Size) return;

        var partial = target + ".part";
        var existing = File.Exists(partial) ? new FileInfo(partial).Length : 0;
        if (existing > package.Size)
        {
            File.Delete(partial);
            existing = 0;
        }

        if (existing < package.Size)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, url);
            if (existing > 0) request.Headers.Range = new RangeHeaderValue(existing, null);
            using var response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, ct).ConfigureAwait(false);
            response.EnsureSuccessStatusCode();
            var resumed = response.StatusCode == HttpStatusCode.PartialContent;
            if (!resumed) existing = 0;

            await using var source = await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
            await using var file = new FileStream(partial, resumed ? FileMode.Append : FileMode.Create, FileAccess.Write);
            var buffer = new byte[1 << 17];
            var done = existing;
            var lastReport = Environment.TickCount64;
            while (true)
            {
                using var stall = CancellationTokenSource.CreateLinkedTokenSource(ct);
                stall.CancelAfter(TimeSpan.FromSeconds(60));
                var read = await source.ReadAsync(buffer, stall.Token).ConfigureAwait(false);
                if (read == 0) break;
                await file.WriteAsync(buffer.AsMemory(0, read), ct).ConfigureAwait(false);
                done += read;
                if (Environment.TickCount64 - lastReport < 200 && done < package.Size) continue;
                lastReport = Environment.TickCount64;
                progress(done, package.Size);
            }
        }

        // A connection that closed early is retried; the partial file is kept and resumed.
        if (new FileInfo(partial).Length != package.Size)
            throw new IOException("The connection closed before the whole file arrived.");
        File.Move(partial, target, overwrite: true);
    }

    private static async Task<string> Sha1Async(string file, CancellationToken ct)
    {
        await using var stream = File.OpenRead(file);
        return Convert.ToHexString(await SHA1.HashDataAsync(stream, ct).ConfigureAwait(false)).ToLowerInvariant();
    }

    /// <summary>Unpacks into a staging folder first so an interrupted extraction never looks installed.</summary>
    internal static void Extract(string archive, string destination, Action<long, long>? progress, CancellationToken ct)
    {
        var staging = destination + ".staging";
        if (Directory.Exists(staging)) Directory.Delete(staging, recursive: true);
        Directory.CreateDirectory(staging);
        var stagingPrefix = Path.GetFullPath(staging) + Path.DirectorySeparatorChar;

        using (var zip = ZipFile.OpenRead(archive))
        {
            var total = zip.Entries.Sum(e => e.Length);
            long done = 0;
            foreach (var entry in zip.Entries)
            {
                ct.ThrowIfCancellationRequested();
                var target = Path.GetFullPath(Path.Combine(staging, entry.FullName));
                if (!target.StartsWith(stagingPrefix, StringComparison.OrdinalIgnoreCase))
                    throw new NovaDroidException($"The archive contains an unsafe path: {entry.FullName}");
                if (entry.FullName.EndsWith('/') || entry.FullName.EndsWith('\\'))
                {
                    Directory.CreateDirectory(target);
                    continue;
                }

                Directory.CreateDirectory(Path.GetDirectoryName(target)!);
                entry.ExtractToFile(target, overwrite: true);
                done += entry.Length;
                progress?.Invoke(done, total);
            }
        }

        Directory.CreateDirectory(destination);
        foreach (var item in Directory.EnumerateFileSystemEntries(staging))
        {
            var final = Path.Combine(destination, Path.GetFileName(item));
            if (Directory.Exists(final)) Directory.Delete(final, recursive: true);
            else if (File.Exists(final)) File.Delete(final);
            Directory.Move(item, final);
        }

        Directory.Delete(staging, recursive: true);
    }
}
