using NovaDroid.Core.Config;
using NovaDroid.Core.Hardware;

namespace NovaDroid.Core.Emulation;

public enum EmulatorState { Stopped, Starting, Booting, Running, Stopping, Failed }

/// <summary>Real, observed milestones of a boot. No percentages are invented.</summary>
public enum BootStage
{
    Preparing,
    LaunchingEngine,
    VirtualMachine,
    GuestKernel,
    AndroidServices,
    Ready,
}

public sealed record LaunchPorts(int Console, int Grpc);

public static class EngineArguments
{
    public static bool UseWifi(InstanceConfig instance) => instance.Network switch
    {
        NetworkMode.WiFi => true,
        NetworkMode.MobileData => false,
        _ => !string.Equals(instance.WifiFailedOnMachine, Environment.MachineName, StringComparison.OrdinalIgnoreCase),
    };

    public static List<string> Build(InstanceConfig instance, LaunchPorts ports, bool wifi, bool hardwareGraphics, bool accelerate, bool wipeData)
    {
        var args = new List<string>
        {
            "-avd", instance.Id,
            "-no-window",
            "-no-metrics",
            "-no-boot-anim",
            "-grpc", ports.Grpc.ToString(),
            "-grpc-use-token",
            "-ports", $"{ports.Console},{ports.Console + 1}",
            // The engine's own "auto" picks software rendering when it has no window, so choose explicitly.
            "-gpu", hardwareGraphics ? "host" : "swiftshader_indirect",
            "-accel", accelerate ? "auto" : "off",
        };

        if (instance.ColdBoot) args.Add("-no-snapshot");
        if (wipeData) args.Add("-wipe-data");
        if (!instance.Audio) args.Add("-no-audio");
        // Host microphone stays closed unless the user turned it on for this instance.
        if (instance.Microphone && instance.Audio) args.Add("-allow-host-audio");
        if (!string.IsNullOrWhiteSpace(instance.DnsServers) && IsDnsList(instance.DnsServers))
        {
            args.Add("-dns-server");
            args.Add(instance.DnsServers.Replace(" ", ""));
        }

        // Bluetooth emulation is never needed; without Wi-Fi the guest goes online over simulated mobile data.
        args.Add("-feature");
        args.Add(wifi ? "-BluetoothEmulation" : "-VirtioWifi,-BluetoothEmulation");
        return args;
    }

    /// <summary>
    /// The configurations to try, in order. Auto settings fall back (virtual Wi-Fi to mobile data,
    /// then hardware to software graphics) when the engine itself dies during boot.
    /// </summary>
    internal static IReadOnlyList<(bool Wifi, bool HardwareGraphics)> Attempts(InstanceConfig instance)
    {
        var wifi = UseWifi(instance);
        var hardware = instance.Gpu != GpuMode.Software;
        var attempts = new List<(bool, bool)> { (wifi, hardware) };
        if (wifi && instance.Network == NetworkMode.Auto) attempts.Add((false, hardware));
        if (hardware && instance.Gpu == GpuMode.Auto)
            attempts.Add((instance.Network == NetworkMode.WiFi, false));
        return attempts;
    }

    public static bool IsDnsList(string value) =>
        value.Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries)
            .All(part => System.Net.IPAddress.TryParse(part, out _));

    public static string StageText(BootStage stage) => stage switch
    {
        BootStage.Preparing => "Preparing the virtual device",
        BootStage.LaunchingEngine => "Starting the engine",
        BootStage.VirtualMachine => "Virtual machine running",
        BootStage.GuestKernel => "Android kernel is up",
        BootStage.AndroidServices => "Starting Android services",
        BootStage.Ready => "Android is ready",
        _ => stage.ToString(),
    };
}
