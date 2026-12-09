using System.Text.Json;
using System.Text.Json.Serialization;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Config;

/// <summary>Human-readable JSON configuration with atomic writes.</summary>
public sealed class ConfigStore(PortableLayout layout)
{
    public static readonly JsonSerializerOptions Json = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        PropertyNameCaseInsensitive = true,
        Converters = { new JsonStringEnumConverter() },
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    public AppSettings LoadSettings() => Load<AppSettings>(layout.SettingsFile) ?? new AppSettings();
    public void SaveSettings(AppSettings settings) => Save(layout.SettingsFile, settings);

    public List<InstanceConfig> LoadInstances() => Load<List<InstanceConfig>>(layout.InstancesFile) ?? [];
    public void SaveInstances(List<InstanceConfig> instances) => Save(layout.InstancesFile, instances);

    public static T? Load<T>(string file) where T : class
    {
        if (!File.Exists(file)) return null;
        try
        {
            return JsonSerializer.Deserialize<T>(File.ReadAllText(file), Json);
        }
        catch (JsonException ex)
        {
            // Keep the broken file for inspection instead of silently overwriting it.
            var backup = file + $".corrupt-{DateTime.Now:yyyyMMddHHmmss}";
            File.Copy(file, backup, overwrite: true);
            Log.Error("config", $"{Path.GetFileName(file)} is not valid JSON; defaults are used and the original was saved as {Path.GetFileName(backup)}", ex);
            return null;
        }
    }

    public static void Save<T>(string file, T value)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        var temp = file + ".tmp";
        File.WriteAllText(temp, JsonSerializer.Serialize(value, Json));
        File.Move(temp, file, overwrite: true);
    }
}
