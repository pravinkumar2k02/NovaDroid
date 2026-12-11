using NovaDroid.Core.Config;

namespace NovaDroid.Core.Hardware;

public sealed record VirtualHardware(int CpuCores, int RamMb, int Width, int Height, int Density, PerformanceProfile Profile);

/// <summary>
/// Turns a profile plus manual overrides into the virtual hardware for one instance,
/// always leaving headroom for Windows.
/// </summary>
public static class PerformancePlanner
{
    public const int MinimumRamMb = 2048;
    private const int ReservedForWindowsMb = 4096;

    public static PerformanceProfile Recommend(HostInfo host)
    {
        if (host.TotalRamMb < 7600 || host.LogicalProcessors <= 4) return PerformanceProfile.Low;
        if (host.TotalRamMb >= 15500 && host.LogicalProcessors >= 12 && host.HasDiscreteGpu) return PerformanceProfile.High;
        return PerformanceProfile.Balanced;
    }

    public static int MaxCores(HostInfo host) =>
        Math.Max(1, host.LogicalProcessors <= 2 ? 1 : host.LogicalProcessors - 2);

    public static int MaxRamMb(HostInfo host) =>
        (int)Math.Max(MinimumRamMb, Math.Min(host.TotalRamMb / 2, host.TotalRamMb - ReservedForWindowsMb));

    public static VirtualHardware Plan(InstanceConfig instance, HostInfo host)
    {
        var profile = instance.Profile == PerformanceProfile.Auto ? Recommend(host) : instance.Profile;
        // Landscape screens at a density that makes them 720dp tall, so Android uses its tablet
        // layout (Android switches at 600dp) instead of looking like a phone.
        var (cores, ram, width, height, density) = profile switch
        {
            PerformanceProfile.Low => (2, 2048, 960, 540, 120),
            PerformanceProfile.High => (Math.Clamp(host.LogicalProcessors / 2, 4, 8), 6144, 1920, 1080, 240),
            _ => (Math.Clamp(host.LogicalProcessors / 2, 2, 4), 3072, 1280, 720, 160),
        };

        return new VirtualHardware(
            Math.Clamp(instance.CpuCores ?? cores, 1, MaxCores(host)),
            Math.Clamp(instance.RamMb ?? ram, MinimumRamMb, MaxRamMb(host)),
            Math.Clamp(instance.Width ?? width, 320, 2560),
            Math.Clamp(instance.Height ?? height, 480, 3840),
            Math.Clamp(instance.Density ?? density, 120, 640),
            profile);
    }

    /// <summary>Reasons to warn before starting; an empty list means nothing stands in the way.</summary>
    public static IReadOnlyList<string> Warnings(VirtualHardware hardware, HostInfo host)
    {
        var warnings = new List<string>();
        if (host.TotalRamMb < MinimumRamMb + ReservedForWindowsMb)
            warnings.Add($"This PC has {host.TotalRamMb / 1024.0:0.#} GB of RAM. Android needs at least 2 GB of its own, so expect heavy swapping.");
        else if (host.AvailableRamMb > 0 && host.AvailableRamMb < hardware.RamMb + 1024)
            warnings.Add($"Only {host.AvailableRamMb / 1024.0:0.#} GB of RAM is free right now and Android is set to use {hardware.RamMb / 1024.0:0.#} GB. Close other programs or choose the Low profile.");
        if (host.OnBattery)
            warnings.Add("The PC is running on battery. Windows lowers processor speed on battery, so Android boots and runs noticeably slower.");
        return warnings;
    }
}
