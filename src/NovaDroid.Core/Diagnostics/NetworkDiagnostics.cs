using System.Diagnostics;
using System.Net;
using System.Net.NetworkInformation;
using NovaDroid.Core.Guest;

namespace NovaDroid.Core.Diagnostics;

public enum CheckState { Pass, Fail, NotRun }

public sealed record Check(string Name, CheckState State, string Detail);

/// <summary>On-demand connectivity checks for Windows and for the running Android instance.</summary>
public static class NetworkDiagnostics
{
    public const string ProbeUrl = "https://connectivitycheck.gstatic.com/generate_204";

    public static async Task<IReadOnlyList<Check>> HostAsync(CancellationToken ct = default)
    {
        var checks = new List<Check>
        {
            new("Windows network connection", NetworkInterface.GetIsNetworkAvailable() ? CheckState.Pass : CheckState.Fail,
                NetworkInterface.GetIsNetworkAvailable() ? "A network adapter is connected." : "No network adapter is connected."),
        };

        var probe = new Uri(ProbeUrl);
        try
        {
            var watch = Stopwatch.StartNew();
            var addresses = await Dns.GetHostAddressesAsync(probe.Host, ct).ConfigureAwait(false);
            checks.Add(new("Windows DNS", CheckState.Pass, $"{probe.Host} → {addresses.FirstOrDefault()} in {watch.ElapsedMilliseconds} ms"));
        }
        catch (Exception ex) when (ex is System.Net.Sockets.SocketException or ArgumentException)
        {
            checks.Add(new("Windows DNS", CheckState.Fail, ex.Message));
        }

        try
        {
            using var client = new HttpClient { Timeout = TimeSpan.FromSeconds(12) };
            var watch = Stopwatch.StartNew();
            using var response = await client.GetAsync(probe, ct).ConfigureAwait(false);
            checks.Add(new("Windows HTTPS", (int)response.StatusCode == 204 ? CheckState.Pass : CheckState.Fail,
                $"HTTP {(int)response.StatusCode} in {watch.ElapsedMilliseconds} ms"));
        }
        catch (Exception ex) when (ex is HttpRequestException || (ex is TaskCanceledException && !ct.IsCancellationRequested))
        {
            checks.Add(new("Windows HTTPS", CheckState.Fail, ex.GetBaseException().Message));
        }

        return checks;
    }

    public static async Task<IReadOnlyList<Check>> GuestAsync(AdbClient adb, AppManager apps, CancellationToken ct = default)
    {
        var checks = new List<Check>();

        var addresses = await adb.ShellAsync("ip -4 -o addr show", ct: ct).ConfigureAwait(false);
        var interfaces = addresses.Output.Split('\n')
            .Select(l => l.Split(' ', StringSplitOptions.RemoveEmptyEntries))
            .Where(p => p.Length > 3 && p[1] != "lo")
            .Select(p => $"{p[1]} {p[3]}")
            .ToList();
        checks.Add(new("Android virtual network", interfaces.Count > 0 ? CheckState.Pass : CheckState.Fail,
            interfaces.Count > 0 ? string.Join(", ", interfaces) : "Android has no network address. Wait a moment after boot, then try again."));

        var validated = await IsValidatedAsync(adb, ct).ConfigureAwait(false);
        checks.Add(new("Android reports internet", validated ? CheckState.Pass : CheckState.Fail,
            validated ? "The default network is validated." : "Android has not validated an internet connection."));

        var probe = ParseProbe(await apps.RunHelperAsync($"net {ProbeUrl}", ct).ConfigureAwait(false));
        checks.Add(new("Android DNS", probe.Dns is not null ? CheckState.Pass : CheckState.Fail,
            probe.Dns ?? probe.Error ?? "No answer."));
        checks.Add(new("Android HTTPS", probe.HttpCode == 204 ? CheckState.Pass : CheckState.Fail,
            probe.HttpCode is { } code ? $"HTTP {code}" : probe.Error ?? "No answer."));
        return checks;
    }

    /// <summary>Android's own verdict, from its connectivity service.</summary>
    public static async Task<bool> IsValidatedAsync(AdbClient adb, CancellationToken ct = default)
    {
        var result = await adb.ShellAsync(
            "dumpsys connectivity 2>/dev/null | grep -E '^Active default network|NetworkAgentInfo\\{' | head -n 12",
            ct: ct).ConfigureAwait(false);
        return ParseValidated(result.Output);
    }

    internal static bool ParseValidated(string dump)
    {
        var lines = dump.Split('\n').Select(l => l.Trim()).ToList();
        var active = lines.FirstOrDefault(l => l.StartsWith("Active default network:", StringComparison.Ordinal));
        var id = active?[(active.IndexOf(':') + 1)..].Trim();
        if (string.IsNullOrEmpty(id) || id == "none") return false;
        return lines.Any(l => l.StartsWith("NetworkAgentInfo{", StringComparison.Ordinal)
                              && l.Contains($"network{{{id}}}", StringComparison.Ordinal)
                              && l.Contains("VALIDATED", StringComparison.Ordinal));
    }

    internal static (string? Dns, int? HttpCode, string? Error) ParseProbe(string output)
    {
        string? dns = null, error = null;
        int? code = null;
        foreach (var line in output.Split('\n').Select(l => l.Trim()))
        {
            var parts = line.Split(' ');
            if (parts[0] == "DNS" && parts.Length >= 3) dns = $"resolved to {parts[1]} in {parts[2]} ms";
            else if (parts[0] == "HTTP" && parts.Length >= 2 && int.TryParse(parts[1], out var value)) code = value;
            else if (parts[0] == "ERR") error = line[3..].Trim();
        }

        return (dns, code, error);
    }
}
