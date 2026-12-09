using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using NovaDroid.App.Controls;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

/// <summary>Apps inside the selected instance: open, stop and uninstall.</summary>
public sealed class AppsPage : UserControl, IPage
{
    private readonly StackPanel _list = Ui.Column(8);
    private readonly TextBlock _status = Ui.Muted("");
    private readonly CheckBox _showSystem = new() { Content = "Show system apps" };
    private readonly TextBox _filter = new() { PlaceholderText = "Search", Width = 240 };
    private IReadOnlyList<InstalledApp> _apps = [];
    private object? _loadedFor;
    private bool _loading;

    public AppsPage()
    {
        var refresh = Ui.Button("Refresh", () => _ = LoadAsync(force: true));
        _showSystem.IsCheckedChanged += (_, _) => Rebuild();
        _filter.TextChanged += (_, _) => Rebuild();
        Content = Ui.Page("Installed apps", "Apps inside the selected Android instance.",
            Ui.Wrap(_filter, _showSystem, refresh), _status, _list);
    }

    public void Activated() => _ = LoadAsync(force: false);

    private async Task LoadAsync(bool force)
    {
        var session = AppServices.Current;
        var manager = AppServices.AppsFor(session);
        if (manager is null)
        {
            _apps = [];
            _loadedFor = null;
            _list.Children.Clear();
            _status.Text = "Start Android to see its apps.";
            return;
        }

        if (_loading || (!force && ReferenceEquals(session, _loadedFor))) return;
        _loading = true;
        _status.Text = "Reading the app list from Android…";
        try
        {
            _apps = await Task.Run(() => manager.ListAsync());
            _loadedFor = session;
            Rebuild();
        }
        catch (Exception ex)
        {
            Log.Warn("ui", "The app list could not be read", ex);
            _status.Text = "The app list could not be read: " + ex.Message;
        }
        finally
        {
            _loading = false;
        }
    }

    /// <summary>Forces a reload the next time the page is shown, for example after an install.</summary>
    public void Invalidate() => _loadedFor = null;

    private void Rebuild()
    {
        _list.Children.Clear();
        var text = _filter.Text?.Trim() ?? "";
        var shown = _apps
            .Where(a => _showSystem.IsChecked == true || !a.System)
            .Where(a => text.Length == 0 || a.Label.Contains(text, StringComparison.CurrentCultureIgnoreCase) || a.Package.Contains(text, StringComparison.OrdinalIgnoreCase))
            .ToList();
        foreach (var app in shown) _list.Children.Add(Row(app));
        _status.Text = shown.Count == 0
            ? _apps.Count == 0 ? "" : "No apps match. Apps you install appear here; tick 'Show system apps' to see the built-in ones."
            : $"{shown.Count} app(s)";
    }

    private Control Row(InstalledApp app)
    {
        var open = Ui.Button("Open", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (AppServices.AppsFor(AppServices.Current) is not { } manager) return;
            await Task.Run(() => manager.LaunchAsync(app));
            (TopLevel.GetTopLevel(this) as MainWindow)?.ShowHome();
        }), accent: true);
        var stop = Ui.Button("Force stop", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (AppServices.AppsFor(AppServices.Current) is not { } manager) return;
            await Task.Run(() => manager.StopAsync(app.Package));
            (TopLevel.GetTopLevel(this) as MainWindow)?.Toast($"{app.Label} was stopped.");
        }));
        var buttons = Ui.Row(8, open, stop);
        if (!app.System)
            buttons.Children.Add(Ui.Button("Uninstall", () => _ = Ui.GuardAsync(this, async () =>
            {
                if (AppServices.AppsFor(AppServices.Current) is not { } manager) return;
                if (!await Ui.ConfirmAsync(this, $"Uninstall {app.Label}?", "The app and its data are removed from this instance.", "Uninstall")) return;
                await Task.Run(() => manager.UninstallAsync(app.Package));
                await LoadAsync(force: true);
            })));
        buttons.VerticalAlignment = VerticalAlignment.Center;

        var details = $"{app.Package}  ·  {(app.Version.Length > 0 ? "version " + app.Version : "no version")}  ·  {Ui.Size(app.TotalBytes >= 0 ? app.TotalBytes : app.ApkBytes)}"
                      + (app.System ? "  ·  system" : "");
        var names = Ui.Column(2, new TextBlock { Text = app.Label, FontWeight = FontWeight.SemiBold }, Ui.Muted(details));
        names.VerticalAlignment = VerticalAlignment.Center;
        names.Margin = new Thickness(12, 0);

        var icon = Icon(app);
        var panel = new DockPanel();
        DockPanel.SetDock(icon, Dock.Left);
        DockPanel.SetDock(buttons, Dock.Right);
        panel.Children.Add(icon);
        panel.Children.Add(buttons);
        panel.Children.Add(names);
        var card = Ui.Card(panel);
        card.Padding = new Thickness(12);
        return card;
    }

    private static Control Icon(InstalledApp app)
    {
        if (app.Icon.Length > 0)
        {
            try
            {
                using var stream = new MemoryStream(Convert.FromBase64String(app.Icon));
                return new Image { Source = new Bitmap(stream), Width = 40, Height = 40 };
            }
            catch (Exception ex) when (ex is FormatException or ArgumentException or InvalidOperationException)
            {
                Log.Debug("ui", $"Icon of {app.Package} could not be decoded: {ex.Message}");
            }
        }

        return new Border
        {
            Width = 40,
            Height = 40,
            CornerRadius = new CornerRadius(10),
            Background = Brushes.SlateGray,
            Child = new TextBlock
            {
                Text = app.Label.Length > 0 ? app.Label[..1].ToUpperInvariant() : "?",
                Foreground = Brushes.White,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            },
        };
    }
}
