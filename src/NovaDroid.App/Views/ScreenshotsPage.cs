using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using NovaDroid.App.Controls;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

/// <summary>Screenshots saved in data\screenshots.</summary>
public sealed class ScreenshotsPage : UserControl, IPage
{
    private const int Shown = 60;
    private readonly WrapPanel _grid = new() { ItemSpacing = 10, LineSpacing = 10 };
    private readonly TextBlock _status = Ui.Muted("");

    public ScreenshotsPage()
    {
        var take = Ui.Button("Take screenshot now", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (TopLevel.GetTopLevel(this) is MainWindow window) await window.TakeScreenshotAsync();
            Load();
        }), accent: true);
        Content = Ui.Page("Screenshots", "Saved inside the portable folder, in data\\screenshots.",
            Ui.Wrap(take, Ui.Button("Open folder", () => Ui.OpenFolder(AppServices.Layout.ScreenshotsDir)), Ui.Button("Refresh", Load)),
            _status, _grid);
    }

    public void Activated() => Load();

    private void Load()
    {
        _grid.Children.Clear();
        var directory = new DirectoryInfo(AppServices.Layout.ScreenshotsDir);
        var files = directory.Exists
            ? directory.GetFiles("*.png").OrderByDescending(f => f.LastWriteTimeUtc).ToList()
            : [];
        _status.Text = files.Count == 0 ? "No screenshots yet."
            : files.Count > Shown ? $"Showing the newest {Shown} of {files.Count}." : $"{files.Count} screenshot(s)";

        foreach (var file in files.Take(Shown))
        {
            Bitmap thumbnail;
            try
            {
                using var stream = file.OpenRead();
                thumbnail = Bitmap.DecodeToWidth(stream, 220);
            }
            catch (Exception ex) when (ex is IOException or ArgumentException or InvalidOperationException)
            {
                Log.Warn("screenshots", $"{file.Name} could not be read", ex);
                continue;
            }

            var delete = Ui.Button("Delete", () => _ = Ui.GuardAsync(this, async () =>
            {
                if (!await Ui.ConfirmAsync(this, "Delete this screenshot?", file.Name, "Delete")) return;
                file.Delete();
                Load();
            }));
            var show = Ui.Button("Show", () => Reveal(file.FullName));
            var card = Ui.Card(Ui.Column(6,
                new Image { Source = thumbnail, Width = 160, Height = 220, Stretch = Stretch.Uniform },
                new TextBlock { Text = file.LastWriteTime.ToString("g"), FontSize = 12, HorizontalAlignment = HorizontalAlignment.Center },
                Ui.Row(6, show, delete)));
            card.Padding = new Thickness(10);
            _grid.Children.Add(card);
        }
    }

    private static void Reveal(string file)
    {
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", $"/select,\"{file}\"")
            {
                UseShellExecute = false,
            });
        }
        catch (System.ComponentModel.Win32Exception ex)
        {
            Log.Warn("ui", "Explorer could not be opened", ex);
        }
    }
}
