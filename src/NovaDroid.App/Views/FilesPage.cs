using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform.Storage;
using NovaDroid.App.Controls;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

/// <summary>Copy files between Windows and Android's shared storage, and see where the space goes.</summary>
public sealed class FilesPage : UserControl, IPage
{
    private readonly TextBlock _path = new() { FontWeight = FontWeight.SemiBold, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock _status = Ui.Muted("");
    private readonly StackPanel _entries = Ui.Column(4);
    private readonly StackPanel _android = Ui.Column(4);
    private readonly StackPanel _folder = Ui.Column(4);
    private string _current = FileSharing.DefaultFolder;
    private object? _loadedFor;
    private bool _loading;

    public FilesPage()
    {
        var up = Ui.Button("Up", () =>
        {
            if (_current == FileSharing.SharedRoot) return;
            _current = _current[.._current.LastIndexOf('/')];
            _ = ListAsync();
        });
        var send = Ui.Button("Send files to this folder…", () => _ = Ui.GuardAsync(this, SendAsync), accent: true);

        Content = Ui.Page("File sharing", "Android's shared storage (/sdcard). Windows files are only visible to Android if you copy them across.",
            Ui.Card(Ui.Column(10,
                Ui.Wrap(up, Ui.Button("Refresh", () => _ = ListAsync()), send,
                    Ui.Button("Open Windows shared folder", () => Ui.OpenFolder(AppServices.Layout.SharedDir))),
                _path, _status, _entries)),
            Ui.Card(Ui.Column(8, Ui.Heading("Android storage"), _android)),
            Ui.Card(Ui.Column(8, Ui.Heading("Space used by the NovaDroid folder"), _folder)));
    }

    private FileSharing? Sharing =>
        AppServices.Current is { State: EmulatorState.Running, Adb: { } adb } ? new FileSharing(adb) : null;

    public void Activated()
    {
        var session = AppServices.Current;
        if (Sharing is null)
        {
            _loadedFor = null;
            _entries.Children.Clear();
            _android.Children.Clear();
            _android.Children.Add(Ui.Muted("Start Android to see its storage."));
            _path.Text = "";
            _status.Text = "Start Android to browse its files.";
        }
        else if (!ReferenceEquals(session, _loadedFor))
        {
            _loadedFor = session;
            _ = ListAsync();
            _ = StorageAsync();
        }

        _ = FolderSizesAsync();
    }

    private async Task ListAsync()
    {
        if (_loading || Sharing is not { } sharing) return;
        _loading = true;
        _path.Text = _current;
        _status.Text = "Reading…";
        try
        {
            var folder = _current;
            var entries = await Task.Run(() => sharing.ListAsync(folder));
            _entries.Children.Clear();
            foreach (var entry in entries.Take(300)) _entries.Children.Add(Row(entry));
            _status.Text = entries.Count == 0 ? "This folder is empty." : entries.Count > 300 ? $"Showing 300 of {entries.Count} items." : "";
        }
        catch (Exception ex)
        {
            Log.Warn("files", "Listing failed", ex);
            _entries.Children.Clear();
            _status.Text = ex.Message;
        }
        finally
        {
            _loading = false;
        }
    }

    private Control Row(RemoteEntry entry)
    {
        var save = Ui.Button("Save to Windows…", () => _ = Ui.GuardAsync(this, () => ReceiveAsync(entry)));
        Control name;
        if (entry.IsDirectory)
        {
            name = Ui.Button("📁 " + entry.Name, () =>
            {
                _current = entry.Path;
                _ = ListAsync();
            });
        }
        else
        {
            name = Ui.Column(0, new TextBlock { Text = entry.Name, TextTrimming = TextTrimming.CharacterEllipsis },
                Ui.Muted($"{Ui.Size(entry.Size)} · {entry.Modified.LocalDateTime:g}"));
        }

        name.VerticalAlignment = VerticalAlignment.Center;
        name.HorizontalAlignment = HorizontalAlignment.Left;
        var panel = new DockPanel();
        DockPanel.SetDock(save, Dock.Right);
        panel.Children.Add(save);
        panel.Children.Add(name);
        return panel;
    }

    private async Task SendAsync()
    {
        if (Sharing is not { } sharing) return;
        var files = await Ui.PickFilesAsync(this, "Choose files to copy to Android", "All files");
        if (files.Count == 0) return;
        var folder = _current;
        _status.Text = $"Copying {files.Count} file(s)…";
        await Task.Run(() => sharing.SendAsync(files, folder));
        await ListAsync();
        await StorageAsync();
    }

    private async Task ReceiveAsync(RemoteEntry entry)
    {
        if (Sharing is not { } sharing || TopLevel.GetTopLevel(this) is not { } top) return;
        Directory.CreateDirectory(AppServices.Layout.SharedDir);
        var folders = await top.StorageProvider.OpenFolderPickerAsync(new FolderPickerOpenOptions
        {
            Title = $"Save {entry.Name} to",
            SuggestedStartLocation = await top.StorageProvider.TryGetFolderFromPathAsync(AppServices.Layout.SharedDir),
        });
        if (folders.Count == 0 || folders[0].TryGetLocalPath() is not { } destination) return;

        if (File.Exists(Path.Combine(destination, entry.Name)) &&
            !await Ui.ConfirmAsync(this, "Replace the file?", $"{entry.Name} already exists in that folder.", "Replace")) return;
        _status.Text = $"Copying {entry.Name}…";
        await Task.Run(() => sharing.ReceiveAsync(entry.Path, destination));
        _status.Text = $"Saved {entry.Name} to {destination}";
    }

    private async Task StorageAsync()
    {
        if (AppServices.AppsFor(AppServices.Current) is not { } manager) return;
        _android.Children.Clear();
        _android.Children.Add(Ui.Muted("Measuring…"));
        try
        {
            var (report, apps) = await Task.Run(async () => (await manager.StorageAsync(), await manager.ListAsync()));
            _android.Children.Clear();
            if (report is not null)
            {
                _android.Children.Add(Ui.Body($"{Ui.Size(report.UsedBytes)} used of {Ui.Size(report.TotalBytes)} · {Ui.Size(report.FreeBytes)} free"));
                _android.Children.Add(new ProgressBar { Maximum = Math.Max(1, report.TotalBytes), Value = report.UsedBytes });
            }

            var sized = apps.Where(a => a.TotalBytes > 0).OrderByDescending(a => a.TotalBytes).Take(10).ToList();
            if (sized.Count > 0) _android.Children.Add(Ui.Muted("Largest apps (program plus data). Uninstall them on the Installed apps page."));
            foreach (var app in sized) _android.Children.Add(Ui.Body($"{app.Label}: {Ui.Size(app.TotalBytes)}"));
        }
        catch (Exception ex)
        {
            Log.Warn("files", "Storage could not be measured", ex);
            _android.Children.Clear();
            _android.Children.Add(Ui.Muted(ex.Message));
        }
    }

    private async Task FolderSizesAsync()
    {
        var layout = AppServices.Layout;
        (string Name, string Path)[] parts =
        [
            ("Android engine", layout.RuntimeDir),
            ("System images", layout.SystemImagesDir),
            ("Instances (apps and files)", layout.AvdHome),
            ("Backups", layout.BackupsDir),
            ("Screenshots", layout.ScreenshotsDir),
            ("Downloads in progress", layout.DownloadsDir),
            ("Logs", layout.LogsDir),
        ];
        var sizes = await Task.Run(() => parts.Select(p => (p.Name, Bytes: SizeOf(p.Path))).ToList());
        _folder.Children.Clear();
        foreach (var (name, bytes) in sizes) _folder.Children.Add(Ui.Body($"{name}: {Ui.Size(bytes)}"));
        _folder.Children.Add(Ui.Muted($"Total: {Ui.Size(sizes.Sum(s => s.Bytes))}"));
        _folder.Children.Add(Ui.Wrap(Ui.Button("Open NovaDroid folder", () => Ui.OpenFolder(layout.Root))));
    }

    private static long SizeOf(string directory)
    {
        if (!Directory.Exists(directory)) return 0;
        var options = new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = true };
        long total = 0;
        foreach (var file in new DirectoryInfo(directory).EnumerateFiles("*", options))
        {
            try { total += file.Length; }
            catch (IOException) { }
        }

        return total;
    }
}
