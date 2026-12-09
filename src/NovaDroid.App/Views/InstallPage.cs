using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using NovaDroid.App.Controls;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

/// <summary>Pick or drop APK files and see exactly what Android said about each one.</summary>
public sealed class InstallPage : UserControl, IPage
{
    private sealed class Job(IReadOnlyList<string> files)
    {
        public IReadOnlyList<string> Files { get; } = files;
        public TextBlock Status { get; } = new() { TextWrapping = TextWrapping.Wrap };
        public ProgressBar Progress { get; } = new() { IsIndeterminate = true, IsVisible = false };
        public StackPanel Actions { get; } = new() { Orientation = Orientation.Horizontal, Spacing = 8 };
        public bool Done { get; set; }
    }

    private readonly StackPanel _jobs = Ui.Column(8);
    private readonly TextBlock _hint = Ui.Muted("");
    private readonly CheckBox _together = new() { Content = "Selected files are parts of one app (split APKs)" };
    private readonly Queue<Job> _queue = new();
    private bool _working;

    public InstallPage()
    {
        var choose = Ui.Button("Choose APK files…", () => _ = Ui.GuardAsync(this, async () =>
        {
            var files = await Ui.PickFilesAsync(this, "Choose Android apps", "Android packages", "*.apk", "*.apks", "*.xapk", "*.apkm");
            if (files.Count > 0) Enqueue(files);
        }), accent: true);

        var drop = new Border
        {
            Classes = { "card" },
            Padding = new Thickness(24, 34),
            Child = new StackPanel
            {
                Spacing = 10,
                HorizontalAlignment = HorizontalAlignment.Center,
                Children =
                {
                    new TextBlock { Text = "Drop .apk files anywhere on this window", FontSize = 16, HorizontalAlignment = HorizontalAlignment.Center },
                    new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Children = { choose } },
                },
            },
        };

        Content = Ui.Page("Install APK",
            "Only install apps from sources you trust. Bundles (.apks, .xapk, .apkm) are supported; apps that need Google services require a Google image.",
            drop, _together, _hint, _jobs);
    }

    public void Activated()
    {
        _hint.Text = AppServices.Current is { State: EmulatorState.Running } session
            ? $"Installing into {session.Instance.Name} ({session.Image.DisplayName}, {string.Join(", ", session.Image.Abis)})."
            : _queue.Count > 0 ? "Waiting for Android to start. Press the power button." : "Start Android first; files chosen now wait until it is ready.";
        _ = RunAsync();
    }

    public void Enqueue(IReadOnlyList<string> files)
    {
        // Several ordinary APKs are separate apps unless the user says they belong together.
        var groups = _together.IsChecked == true && files.Count > 1
            ? [files]
            : files.Select(f => (IReadOnlyList<string>)[f]).ToList();

        foreach (var group in groups)
        {
            var job = new Job(group);
            var name = string.Join(", ", group.Select(Path.GetFileName));
            job.Status.Text = "Waiting";
            _jobs.Children.Insert(0, Ui.Card(Ui.Column(8,
                new TextBlock { Text = name, FontWeight = FontWeight.SemiBold, TextWrapping = TextWrapping.Wrap },
                job.Progress, job.Status, job.Actions)));
            _queue.Enqueue(job);
        }

        Activated();
    }

    private async Task RunAsync()
    {
        if (_working) return;
        _working = true;
        try
        {
            while (_queue.Count > 0)
            {
                var session = AppServices.Current;
                var manager = AppServices.AppsFor(session);
                if (manager is null) return;

                var job = _queue.Dequeue();
                job.Progress.IsVisible = true;
                var progress = new Progress<string>(text => { if (!job.Done) job.Status.Text = text + "…"; });
                InstallResult result;
                try
                {
                    result = await Task.Run(() => manager.InstallAsync(job.Files, progress));
                }
                catch (Exception ex)
                {
                    Log.Error("apps", "Installation failed unexpectedly", ex);
                    result = new InstallResult(false, "Installation failed", ex.Message);
                }

                job.Done = true;
                job.Progress.IsVisible = false;
                Show(job, result);
            }
        }
        finally
        {
            _working = false;
        }
    }

    private void Show(Job job, InstallResult result)
    {
        job.Status.Text = $"{(result.Success ? "✓" : "✗")} {result.Title}. {result.Detail}";
        job.Status[!TextBlock.ForegroundProperty] = this.GetResourceObservable(result.Success ? "NovaGood" : "NovaBad").ToBinding();
        if (!result.Success || result.PackageName is not { } package) return;

        job.Actions.Children.Add(Ui.Button("Open app", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (AppServices.AppsFor(AppServices.Current) is not { } manager) return;
            var app = (await Task.Run(() => manager.ListAsync())).FirstOrDefault(a => a.Package == package)
                      ?? new InstalledApp { Package = package, Label = package };
            await Task.Run(() => manager.LaunchAsync(app));
            (TopLevel.GetTopLevel(this) as MainWindow)?.ShowHome();
        }), accent: true));
    }
}
