using System.IO.Compression;
using NovaDroid.Core.Config;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Emulation;

/// <summary>Creates, deletes, backs up and restores Android instances. Each has its own data folder.</summary>
public sealed class InstanceManager
{
    private readonly PortableLayout _layout;
    private readonly ConfigStore _store;
    private readonly List<InstanceConfig> _instances;

    public InstanceManager(PortableLayout layout, ConfigStore store)
    {
        _layout = layout;
        _store = store;
        _instances = store.LoadInstances().Where(i => IsValidId(i.Id)).ToList();
    }

    public IReadOnlyList<InstanceConfig> Instances => _instances;

    public InstanceConfig? Find(string? id) => _instances.FirstOrDefault(i => i.Id == id);

    public void Save() => _store.SaveInstances(_instances);

    // Ids become folder names and command line arguments, so only a safe alphabet is allowed.
    internal static bool IsValidId(string id) =>
        id.Length is > 0 and <= 40 && id.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '_');

    public InstanceConfig Create(string name, string imageId, int storageGb = 8)
    {
        name = name.Trim();
        if (name.Length == 0) name = "Android";
        var number = 1;
        string id;
        do { id = $"nova{number++}"; }
        while (_instances.Any(i => i.Id == id) || Directory.Exists(_layout.AvdDir(id)));

        var instance = new InstanceConfig { Id = id, Name = name, ImageId = imageId, StorageGb = storageGb };
        _instances.Add(instance);
        Save();
        Log.Info("instances", $"Created {id} '{name}' from {imageId}");
        return instance;
    }

    public void Delete(InstanceConfig instance)
    {
        if (!IsValidId(instance.Id)) throw new NovaDroidException("Invalid instance id.");
        var directory = _layout.AvdDir(instance.Id);
        if (Directory.Exists(directory)) Directory.Delete(directory, recursive: true);
        File.Delete(_layout.AvdIni(instance.Id));
        _instances.Remove(instance);
        Save();
        Log.Info("instances", $"Deleted {instance.Id}");
    }

    public bool HasData(InstanceConfig instance) =>
        File.Exists(Path.Combine(_layout.AvdDir(instance.Id), "userdata-qemu.img"));

    public long DiskUsageBytes(InstanceConfig instance)
    {
        var directory = _layout.AvdDir(instance.Id);
        if (!Directory.Exists(directory)) return 0;
        long total = 0;
        foreach (var file in Directory.EnumerateFiles(directory, "*", SearchOption.AllDirectories))
        {
            try { total += new FileInfo(file).Length; }
            catch (IOException) { }
        }

        return total;
    }

    /// <summary>Zips a stopped instance. The archive is written to a temporary name until complete.</summary>
    public async Task<string> BackupAsync(InstanceConfig instance, IProgress<double>? progress = null, CancellationToken ct = default)
    {
        var source = _layout.AvdDir(instance.Id);
        if (!HasData(instance)) throw new NovaDroidException("This instance has no data to back up yet.", "Start it once first.");
        EnsureNotInUse(instance);
        Directory.CreateDirectory(_layout.BackupsDir);
        var target = Path.Combine(_layout.BackupsDir, $"{instance.Id}-{DateTime.Now:yyyyMMdd-HHmmss}.novabackup");
        var temporary = target + ".part";

        var files = Directory.EnumerateFiles(source, "*", SearchOption.AllDirectories)
            .Where(f => !f.Contains(".lock", StringComparison.OrdinalIgnoreCase)).ToList();
        var total = Math.Max(1, files.Sum(f => new FileInfo(f).Length));

        try
        {
            await Task.Run(() =>
            {
                long done = 0;
                using var zip = ZipFile.Open(temporary, ZipArchiveMode.Create);
                foreach (var file in files)
                {
                    ct.ThrowIfCancellationRequested();
                    zip.CreateEntryFromFile(file, Path.GetRelativePath(source, file).Replace('\\', '/'), CompressionLevel.Fastest);
                    done += new FileInfo(file).Length;
                    progress?.Report((double)done / total);
                }

                using var marker = new StreamWriter(zip.CreateEntry("novadroid-backup.txt").Open());
                marker.WriteLine(instance.ImageId);
            }, ct).ConfigureAwait(false);
            File.Move(temporary, target);
        }
        finally
        {
            if (File.Exists(temporary)) File.Delete(temporary);
        }

        Log.Info("instances", $"Backed up {instance.Id} to {Path.GetFileName(target)}");
        return target;
    }

    /// <summary>
    /// Restores a backup. The current data is only removed after the archive has been unpacked completely.
    /// </summary>
    public async Task RestoreAsync(InstanceConfig instance, string backupFile, CancellationToken ct = default)
    {
        EnsureNotInUse(instance);
        var target = _layout.AvdDir(instance.Id);
        var staging = target + ".restore";
        var previous = target + ".previous";

        await Task.Run(() =>
        {
            using (var zip = ZipFile.OpenRead(backupFile))
            {
                var marker = zip.GetEntry("novadroid-backup.txt")
                             ?? throw new NovaDroidException("This file is not a NovaDroid backup.");
                using var reader = new StreamReader(marker.Open());
                var imageId = reader.ReadLine()?.Trim();
                if (imageId != instance.ImageId)
                    throw new NovaDroidException("The backup was made with a different Android image.",
                        $"Create an instance using {imageId} and restore into that one.");
            }

            if (Directory.Exists(staging)) Directory.Delete(staging, recursive: true);
            Directory.CreateDirectory(staging);
            // ZipFile rejects entries that would land outside the destination folder.
            ZipFile.ExtractToDirectory(backupFile, staging);
            File.Delete(Path.Combine(staging, "novadroid-backup.txt"));

            if (Directory.Exists(previous)) Directory.Delete(previous, recursive: true);
            if (Directory.Exists(target)) Directory.Move(target, previous);
            try
            {
                Directory.Move(staging, target);
            }
            catch
            {
                if (Directory.Exists(previous)) Directory.Move(previous, target);
                throw;
            }

            if (Directory.Exists(previous)) Directory.Delete(previous, recursive: true);
        }, ct).ConfigureAwait(false);
        Log.Info("instances", $"Restored {instance.Id} from {Path.GetFileName(backupFile)}");
    }

    private void EnsureNotInUse(InstanceConfig instance)
    {
        var disk = Path.Combine(_layout.AvdDir(instance.Id), "userdata-qemu.img.qcow2");
        if (!File.Exists(disk)) return;
        try
        {
            using var _ = new FileStream(disk, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
        }
        catch (IOException ex)
        {
            throw new NovaDroidException("Stop this instance first.", null, ex);
        }
    }
}
