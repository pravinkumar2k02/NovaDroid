using System.Reflection;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Threading;
using NovaDroid.App.Controls;
using NovaDroid.Core.Diagnostics;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

/// <summary>What works on this PC, what the network can reach, and what was logged.</summary>
public sealed class DiagnosticsPage : UserControl, IPage
{
    private readonly StackPanel _system = Ui.Column(6);
    private readonly StackPanel _network = Ui.Column(6);
    private readonly TextBox _log = new()
    {
        IsReadOnly = true, AcceptsReturn = true, Height = 260, FontFamily = new FontFamily("Cascadia Mono, Consolas"),
        FontSize = 12, TextWrapping = TextWrapping.NoWrap,
    };
    private readonly CheckBox _problemsOnly = new() { Content = "Warnings and errors only" };
    private readonly Button _runNetwork;
    private readonly TextBlock _exported = Ui.Muted("");

    public DiagnosticsPage()
    {
        _runNetwork = Ui.Button("Run network checks", () => _ = Ui.GuardAsync(this, NetworkAsync), accent: true);
        _problemsOnly.IsCheckedChanged += (_, _) => ShowLog();
        var export = Ui.Button("Export diagnostics…", () => _ = Ui.GuardAsync(this, async () =>
        {
            var file = await Task.Run(() => SystemReport.Export(AppServices.Layout, AppServices.Host, Version));
            _exported.Text = $"Saved data\\{Path.GetFileName(file)}. Look through it before sharing; account and computer names are removed, but apps can write anything to logs.";
            Ui.OpenFolder(AppServices.Layout.DataDir);
        }));

        Content = Ui.Page("Diagnostics", $"NovaDroid {Version}. Everything stays on this PC; nothing is sent anywhere automatically.",
            Ui.Card(Ui.Column(10, Ui.Heading("This PC and folder"), _system, Ui.Wrap(Ui.Button("Check again", RefreshSystem)))),
            Ui.Card(Ui.Column(10, Ui.Heading("Network"),
                Ui.Muted("Contacts connectivitycheck.gstatic.com from Windows and from Android."), Ui.Wrap(_runNetwork), _network)),
            Ui.Card(Ui.Column(10, Ui.Heading("Log"), _problemsOnly, _log,
                Ui.Wrap(Ui.Button("Refresh", ShowLog), Ui.Button("Open logs folder", () => Ui.OpenFolder(AppServices.Layout.LogsDir)), export),
                _exported)));
    }

    private static string Version =>
        typeof(DiagnosticsPage).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0] ?? "";

    public void Activated()
    {
        RefreshSystem();
        ShowLog();
    }

    private Control Line(Check check)
    {
        var (mark, brush) = check.State switch
        {
            CheckState.Pass => ("✓", "NovaGood"),
            CheckState.Fail => ("✗", "NovaBad"),
            _ => ("–", "NovaMuted"),
        };
        var symbol = new TextBlock { Text = mark, Width = 20, FontWeight = FontWeight.Bold, [!TextBlock.ForegroundProperty] = this.GetResourceObservable(brush).ToBinding() };
        var grid = new Grid { ColumnDefinitions = new ColumnDefinitions("20,200,*"), ColumnSpacing = 6 };
        var name = Ui.Body(check.Name);
        var detail = Ui.Muted(check.Detail);
        Grid.SetColumn(name, 1);
        Grid.SetColumn(detail, 2);
        grid.Children.Add(symbol);
        grid.Children.Add(name);
        grid.Children.Add(detail);
        return grid;
    }

    private void RefreshSystem()
    {
        AppServices.RefreshHost();
        _system.Children.Clear();
        foreach (var check in SystemReport.Checks(AppServices.Layout, AppServices.Host)) _system.Children.Add(Line(check));
    }

    private async Task NetworkAsync()
    {
        _runNetwork.IsEnabled = false;
        _network.Children.Clear();
        _network.Children.Add(new ProgressBar { IsIndeterminate = true });
        try
        {
            var checks = new List<Check>(await Task.Run(() => NetworkDiagnostics.HostAsync()));
            var session = AppServices.Current;
            if (AppServices.AppsFor(session) is { } apps && session?.Adb is { } adb)
                checks.AddRange(await Task.Run(() => NetworkDiagnostics.GuestAsync(adb, apps)));
            else
                checks.Add(new Check("Android network", CheckState.NotRun, "Start Android to check its connection."));

            _network.Children.Clear();
            foreach (var check in checks) _network.Children.Add(Line(check));
        }
        finally
        {
            _runNetwork.IsEnabled = true;
            if (_network.Children is [ProgressBar]) _network.Children.Clear();
        }
    }

    private void ShowLog()
    {
        var entries = Log.Snapshot().Where(e => _problemsOnly.IsChecked != true || e.Level >= LogLevel.Warn);
        _log.Text = string.Join(Environment.NewLine,
            entries.Select(e => $"{e.Time:HH:mm:ss} {e.Level,-5} {e.Category}: {e.Message}"));
        Dispatcher.UIThread.Post(() => _log.CaretIndex = _log.Text?.Length ?? 0, DispatcherPriority.Background);
    }
}
