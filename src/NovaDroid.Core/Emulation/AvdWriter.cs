using System.Text;
using NovaDroid.Core.Config;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;

namespace NovaDroid.Core.Emulation;

/// <summary>
/// Writes the virtual device definition. Rewritten before every start so the absolute path the
/// engine requires always matches where the portable folder is now. User data is never touched.
/// </summary>
public static class AvdWriter
{
    public static void Write(PortableLayout layout, InstanceConfig instance, SystemImage image, VirtualHardware hardware)
    {
        var avdDir = layout.AvdDir(instance.Id);
        Directory.CreateDirectory(avdDir);

        File.WriteAllText(layout.AvdIni(instance.Id), string.Join("\r\n",
            "avd.ini.encoding=UTF-8",
            $"path={avdDir}",
            $@"path.rel=avd\{instance.Id}.avd",
            $"target=android-{image.ApiLevel}",
            ""), new UTF8Encoding(false));

        File.WriteAllText(Path.Combine(avdDir, "config.ini"), BuildConfig(instance, image, hardware), new UTF8Encoding(false));
    }

    internal static string BuildConfig(InstanceConfig instance, SystemImage image, VirtualHardware hardware)
    {
        static string YesNo(bool value) => value ? "yes" : "no";
        var camera = instance.Camera switch
        {
            CameraMode.Webcam => "webcam0",
            CameraMode.Emulated => "emulated",
            _ => "none",
        };

        var values = new SortedDictionary<string, string>(StringComparer.Ordinal)
        {
            ["AvdId"] = instance.Id,
            ["PlayStore.enabled"] = image.HasPlayStore ? "true" : "false",
            ["abi.type"] = image.Abi,
            ["avd.ini.displayname"] = Sanitize(instance.Name),
            ["avd.ini.encoding"] = "UTF-8",
            ["disk.dataPartition.size"] = $"{Math.Clamp(instance.StorageGb, 4, 256)}G",
            ["fastboot.forceColdBoot"] = YesNo(instance.ColdBoot),
            ["hw.accelerometer"] = "yes",
            ["hw.audioInput"] = YesNo(instance.Microphone),
            ["hw.audioOutput"] = YesNo(instance.Audio),
            ["hw.battery"] = "yes",
            ["hw.camera.back"] = camera,
            ["hw.camera.front"] = instance.Camera == CameraMode.Emulated ? "emulated" : "none",
            ["hw.cpu.arch"] = "x86_64",
            ["hw.cpu.ncore"] = hardware.CpuCores.ToString(),
            ["hw.gps"] = "yes",
            ["hw.gpu.enabled"] = "yes",
            ["hw.keyboard"] = "yes",
            ["hw.lcd.density"] = hardware.Density.ToString(),
            ["hw.lcd.height"] = hardware.Height.ToString(),
            ["hw.lcd.width"] = hardware.Width.ToString(),
            ["hw.mainKeys"] = "no",
            ["hw.ramSize"] = hardware.RamMb.ToString(),
            ["hw.sdCard"] = "no",
            ["hw.sensors.orientation"] = "yes",
            ["image.sysdir.1"] = image.SysDir,
            ["showDeviceFrame"] = "no",
            ["tag.display"] = image.Flavor,
            ["tag.id"] = image.Tag,
            ["vm.heapSize"] = hardware.RamMb >= 4096 ? "512" : "256",
        };

        var text = new StringBuilder();
        foreach (var (key, value) in values)
            text.Append(key).Append('=').Append(value).Append("\r\n");
        return text.ToString();
    }

    private static string Sanitize(string name) =>
        new(name.Where(c => c is >= ' ' and < (char)127 and not '=' ).ToArray());
}
