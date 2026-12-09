using System.Runtime.InteropServices;
using Microsoft.Win32;
using NovaDroid.Core.Logging;

namespace NovaDroid.Core.Hardware;

public enum VirtualizationState
{
    /// <summary>Windows Hypervisor Platform answers and a hypervisor is running.</summary>
    Available,
    /// <summary>The Windows Hypervisor Platform feature is not turned on.</summary>
    FeatureDisabled,
    /// <summary>The feature is present but no hypervisor is running (often disabled in firmware).</summary>
    HypervisorNotRunning,
    Unknown,
}

public sealed record HostInfo(
    string CpuName,
    int LogicalProcessors,
    long TotalRamMb,
    long AvailableRamMb,
    IReadOnlyList<string> Gpus,
    string WindowsVersion,
    Architecture Architecture,
    VirtualizationState Virtualization,
    double FreeDiskGb,
    bool OnBattery)
{
    public bool HasDiscreteGpu => Gpus.Any(g =>
        g.Contains("NVIDIA", StringComparison.OrdinalIgnoreCase) ||
        g.Contains("Radeon RX", StringComparison.OrdinalIgnoreCase) ||
        g.Contains("Radeon Pro", StringComparison.OrdinalIgnoreCase) ||
        g.Contains("Arc(TM) A", StringComparison.OrdinalIgnoreCase) ||
        g.Contains("Arc(TM) B", StringComparison.OrdinalIgnoreCase));

    public bool IsEngineSupported => Architecture == Architecture.X64;

    public static HostInfo Detect(string dataRoot)
    {
        var (total, available) = Memory();
        double freeGb = 0;
        try
        {
            freeGb = new DriveInfo(Path.GetPathRoot(Path.GetFullPath(dataRoot))!).AvailableFreeSpace / 1e9;
        }
        catch (Exception ex) when (ex is IOException or ArgumentException or UnauthorizedAccessException)
        {
            Log.Warn("hardware", "Free disk space could not be read", ex);
        }

        return new HostInfo(
            CpuNameFromRegistry(),
            Environment.ProcessorCount,
            total,
            available,
            GpuNames(),
            DescribeWindows(),
            RuntimeInformation.OSArchitecture,
            DetectVirtualization(),
            freeGb,
            IsOnBattery());
    }

    public static (long TotalMb, long AvailableMb) Memory()
    {
        var status = new NativeMethods.MemoryStatusEx { Length = (uint)Marshal.SizeOf<NativeMethods.MemoryStatusEx>() };
        return NativeMethods.GlobalMemoryStatusEx(ref status)
            ? ((long)(status.TotalPhys / (1024 * 1024)), (long)(status.AvailPhys / (1024 * 1024)))
            : (0, 0);
    }

    public static bool IsOnBattery() =>
        NativeMethods.GetSystemPowerStatus(out var power) && power.AcLineStatus == 0;

    public static VirtualizationState DetectVirtualization()
    {
        try
        {
            // WHvCapabilityCodeHypervisorPresent = 0
            var result = NativeMethods.WHvGetCapability(0, out var present, sizeof(int), out _);
            if (result != 0) return VirtualizationState.HypervisorNotRunning;
            return present != 0 ? VirtualizationState.Available : VirtualizationState.HypervisorNotRunning;
        }
        catch (DllNotFoundException)
        {
            return VirtualizationState.FeatureDisabled;
        }
        catch (EntryPointNotFoundException)
        {
            return VirtualizationState.Unknown;
        }
    }

    public static string DescribeVirtualization(VirtualizationState state) => state switch
    {
        VirtualizationState.Available => "Hardware acceleration is available (Windows Hypervisor Platform).",
        VirtualizationState.FeatureDisabled =>
            "Windows Hypervisor Platform is off. An administrator can enable it under 'Turn Windows features on or off' and restart. NovaDroid never changes Windows settings itself.",
        VirtualizationState.HypervisorNotRunning =>
            "No hypervisor is running. Turn on CPU virtualization (Intel VT-x or AMD-V) in the PC's firmware settings, enable 'Windows Hypervisor Platform' in Windows features, then restart.",
        _ => "Virtualization support could not be determined.",
    };

    private static string CpuNameFromRegistry()
    {
        try
        {
            using var key = Registry.LocalMachine.OpenSubKey(@"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
            return (key?.GetValue("ProcessorNameString") as string)?.Trim() ?? "Unknown processor";
        }
        catch (Exception ex) when (ex is System.Security.SecurityException or UnauthorizedAccessException or IOException)
        {
            return "Unknown processor";
        }
    }

    private static IReadOnlyList<string> GpuNames()
    {
        var names = new List<string>();
        for (uint i = 0; i < 16; i++)
        {
            var device = new NativeMethods.DisplayDevice { Size = (uint)Marshal.SizeOf<NativeMethods.DisplayDevice>() };
            if (!NativeMethods.EnumDisplayDevices(null, i, ref device, 0)) break;
            const uint mirroringDriver = 0x8;
            if ((device.StateFlags & mirroringDriver) != 0) continue;
            if (!string.IsNullOrWhiteSpace(device.DeviceString) && !names.Contains(device.DeviceString))
                names.Add(device.DeviceString);
        }

        return names;
    }

    private static string DescribeWindows()
    {
        var v = Environment.OSVersion.Version;
        var name = v.Build >= 22000 ? "Windows 11" : "Windows 10";
        return $"{name} (build {v.Build})";
    }
}
