namespace NovaDroid.Core.Config;

public enum PerformanceProfile { Auto, Low, Balanced, High }
public enum GpuMode { Auto, Hardware, Software }
public enum CameraMode { None, Emulated, Webcam }
public enum NetworkMode { Auto, WiFi, MobileData }
public enum AppTheme { Dark, Light }

public sealed class AppSettings
{
    public AppTheme Theme { get; set; } = AppTheme.Dark;
    public string? SelectedInstanceId { get; set; }
    public bool ShareClipboard { get; set; } = true;
    public bool StartAndroidOnLaunch { get; set; }
    public List<LicenseAcceptance> AcceptedLicenses { get; set; } = [];
}

/// <summary>Records which licence text the user agreed to, and when.</summary>
public sealed class LicenseAcceptance
{
    public string LicenseId { get; set; } = "";
    public string TextSha256 { get; set; } = "";
    public DateTimeOffset AcceptedAt { get; set; }
}

public sealed class InstanceConfig
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    /// <summary>Package id of the system image, for example system-images;android-36;default;x86_64.</summary>
    public string ImageId { get; set; } = "";
    public PerformanceProfile Profile { get; set; } = PerformanceProfile.Auto;

    // Manual overrides. Null means "use the profile's value".
    public int? CpuCores { get; set; }
    public int? RamMb { get; set; }
    public int? Width { get; set; }
    public int? Height { get; set; }
    public int? Density { get; set; }

    public int StorageGb { get; set; } = 8;
    public GpuMode Gpu { get; set; } = GpuMode.Auto;
    public bool HardwareAcceleration { get; set; } = true;
    public bool Audio { get; set; } = true;
    public bool Microphone { get; set; }
    public CameraMode Camera { get; set; } = CameraMode.None;
    public NetworkMode Network { get; set; } = NetworkMode.Auto;
    public string? DnsServers { get; set; }
    public bool ColdBoot { get; set; } = true;

    /// <summary>
    /// Set to the machine name when virtual Wi-Fi crashed here, so Auto goes straight to mobile data.
    /// Moving the folder to another PC retries Wi-Fi.
    /// </summary>
    public string? WifiFailedOnMachine { get; set; }
}
