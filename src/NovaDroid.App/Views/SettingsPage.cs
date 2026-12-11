using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using NovaDroid.App.Controls;
using NovaDroid.Core;
using NovaDroid.Core.Config;
using NovaDroid.Core.Emulation;

namespace NovaDroid.App.Views;

/// <summary>Interface preferences, instances, the selected instance's devices, and backups.</summary>
public sealed class SettingsPage(MainWindow owner) : UserControl, IPage
{
    private sealed record Choice<T>(string Text, T Value)
    {
        public override string ToString() => Text;
    }

    private string _key = "";
    private bool _busy;

    public void Activated()
    {
        var selected = AppServices.Selected;
        var key = $"{selected?.Id}|{string.Join(',', AppServices.Instances.Instances.Select(i => i.Id + i.Name))}|" +
                  $"{AppServices.IsActive(selected)}|{AppServices.Images.Count}";
        // Rebuilding on every boot-stage change would throw away what is being typed.
        if (_busy || (key == _key && Content is not null)) return;
        _key = key;
        Build();
    }

    private void Rebuild()
    {
        _key = "";
        Activated();
    }

    private void Build()
    {
        var selected = AppServices.Selected;
        Content = Ui.Page("Settings", null,
            InterfaceCard(),
            InstancesCard(),
            selected is null ? null : DeviceCard(selected),
            selected is null ? null : BackupCard(selected));
    }

    private static ComboBox Combo<T>(IEnumerable<(string Text, T Value)> items, T current, Action<T> changed)
    {
        var box = new ComboBox { MinWidth = 240 };
        foreach (var (text, value) in items)
        {
            var item = new Choice<T>(text, value);
            box.Items.Add(item);
            if (EqualityComparer<T>.Default.Equals(value, current)) box.SelectedItem = item;
        }

        box.SelectionChanged += (_, _) =>
        {
            if (box.SelectedItem is Choice<T> choice) changed(choice.Value);
        };
        return box;
    }

    private static CheckBox Check(string text, bool value, Action<bool> changed)
    {
        var box = new CheckBox { Content = text, IsChecked = value };
        box.IsCheckedChanged += (_, _) => changed(box.IsChecked == true);
        return box;
    }

    private static Control InterfaceCard()
    {
        var settings = AppServices.Settings;
        return Ui.Card(Ui.Column(10, Ui.Heading("Interface"),
            Ui.Field("Theme", Combo([("Dark", AppTheme.Dark), ("Light", AppTheme.Light)], settings.Theme, theme =>
            {
                settings.Theme = theme;
                App.ApplyTheme(theme);
                AppServices.SaveSettings();
            })),
            Check("Share the clipboard between Windows and Android", settings.ShareClipboard, on =>
            {
                settings.ShareClipboard = on;
                AppServices.SaveSettings();
            }),
            Check("Start Android when NovaDroid opens", settings.StartAndroidOnLaunch, on =>
            {
                settings.StartAndroidOnLaunch = on;
                AppServices.SaveSettings();
            })));
    }

    // ---- instances ----

    private Control InstancesCard()
    {
        var column = Ui.Column(10, Ui.Heading("Instances"),
            Ui.Muted("Each instance is a separate Android with its own apps and data."));
        var selected = AppServices.Selected;
        foreach (var instance in AppServices.Instances.Instances.ToList())
            column.Children.Add(InstanceRow(instance, instance == selected));

        if (AppServices.Images.Count > 0)
        {
            var name = new TextBox { PlaceholderText = "Name of the new instance", Width = 220, MaxLength = 60 };
            var imageId = AppServices.Images[0].Id;
            var image = Combo(AppServices.Images.Select(i => (i.DisplayName, i.Id)), imageId, id => imageId = id);
            column.Children.Add(Ui.Wrap(name, image, Ui.Button("Create instance", () => _ = Ui.GuardAsync(this, () =>
            {
                var created = AppServices.Instances.Create(name.Text ?? "", imageId);
                AppServices.Select(created);
                Rebuild();
                return Task.CompletedTask;
            }))));
        }

        column.Children.Add(Ui.Wrap(Ui.Button("Get Android images…", owner.ShowSetup)));
        return Ui.Card(column);
    }

    private Control InstanceRow(InstanceConfig instance, bool selected)
    {
        var running = AppServices.IsActive(instance);
        var image = AppServices.ImageFor(instance);
        var size = Ui.Muted($"{image?.DisplayName ?? "image missing"} · {(running ? "running" : "stopped")}");
        _ = Task.Run(() => AppServices.Instances.DiskUsageBytes(instance)).ContinueWith(
            t => size.Text += $" · {Ui.Size(t.Result)} on disk",
            CancellationToken.None, TaskContinuationOptions.OnlyOnRanToCompletion, TaskScheduler.FromCurrentSynchronizationContext());

        var use = Ui.Button(selected ? "Selected" : "Select", () => { AppServices.Select(instance); Rebuild(); });
        use.IsEnabled = !selected;
        var power = Ui.Button(running ? "Stop" : "Start", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (AppServices.IsActive(instance)) await AppServices.StopAsync(instance);
            else
            {
                AppServices.Select(instance);
                owner.ShowHome();
                await AppServices.StartAsync(instance);
            }

            Rebuild();
        }));
        var rename = Ui.Button("Rename", () => _ = Ui.GuardAsync(this, async () =>
        {
            var name = (await Ui.PromptAsync(this, "Rename instance", instance.Name, "Rename"))?.Trim();
            if (string.IsNullOrEmpty(name)) return;
            instance.Name = name;
            AppServices.Instances.Save();
            AppServices.Select(AppServices.Selected!);
            Rebuild();
        }));
        var delete = Ui.Button("Delete", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (!await Ui.ConfirmAsync(this, $"Delete {instance.Name}?",
                    "Its apps, files and settings are permanently removed. Backups are kept.", "Delete")) return;
            AppServices.Instances.Delete(instance);
            if (AppServices.Selected is { } next) AppServices.Select(next);
            Rebuild();
        }));
        delete.IsEnabled = !running;

        var names = Ui.Column(2, new TextBlock { Text = instance.Name, FontWeight = selected ? FontWeight.Bold : FontWeight.Normal }, size);
        var panel = new DockPanel();
        var buttons = Ui.Row(6, use, power, rename, delete);
        DockPanel.SetDock(buttons, Dock.Right);
        panel.Children.Add(buttons);
        panel.Children.Add(names);
        return panel;
    }

    // ---- the selected instance ----

    private Control DeviceCard(InstanceConfig instance)
    {
        void Save() => AppServices.Instances.Save();

        NumericUpDown Number(int? value, int minimum, int maximum, Action<int?> changed)
        {
            var box = new NumericUpDown
            {
                Minimum = minimum, Maximum = maximum, Increment = 1, FormatString = "0", Width = 160,
                Value = value, PlaceholderText = "profile",
            };
            box.ValueChanged += (_, e) =>
            {
                changed(e.NewValue is { } number ? (int)number : null);
                Save();
            };
            return box;
        }

        var width = Number(instance.Width, 320, 2560, v => instance.Width = v);
        var height = Number(instance.Height, 480, 3840, v => instance.Height = v);
        var density = Number(instance.Density, 120, 640, v => instance.Density = v);
        var presets = new ComboBox { MinWidth = 240, PlaceholderText = "Choose a preset" };
        (string Text, int? Width, int? Height, int? Density)[] sizes =
        [
            ("Follow the performance profile (landscape)", null, null, null),
            ("Desktop 960 × 540", 960, 540, 120),
            ("Desktop 1280 × 720", 1280, 720, 160),
            ("Desktop 1600 × 900", 1600, 900, 200),
            ("Desktop 1920 × 1080", 1920, 1080, 240),
            ("Desktop 2560 × 1440", 2560, 1440, 320),
            ("Phone 540 × 960", 540, 960, 240),
            ("Phone 720 × 1280", 720, 1280, 320),
            ("Phone 1080 × 1920", 1080, 1920, 420),
            ("Phone 1080 × 2400", 1080, 2400, 420),
            ("Tablet, upright 1600 × 2560", 1600, 2560, 320),
        ];
        foreach (var size in sizes) presets.Items.Add(size.Text);
        presets.SelectionChanged += (_, _) =>
        {
            if (presets.SelectedIndex < 0) return;
            var size = sizes[presets.SelectedIndex];
            width.Value = size.Width;
            height.Value = size.Height;
            density.Value = size.Density;
        };

        var dns = new TextBox { Text = instance.DnsServers, PlaceholderText = "automatic", Width = 260 };
        var dnsError = Ui.Muted("");
        dns.TextChanged += (_, _) =>
        {
            var value = dns.Text?.Trim() ?? "";
            var valid = value.Length == 0 || EngineArguments.IsDnsList(value);
            dnsError.Text = valid ? "" : "Enter IP addresses separated by commas.";
            if (!valid) return;
            instance.DnsServers = value.Length == 0 ? null : value;
            Save();
        };

        var microphone = new CheckBox { Content = "Let Android use the Windows microphone", IsChecked = instance.Microphone };
        microphone.IsCheckedChanged += async (_, _) =>
        {
            var on = microphone.IsChecked == true;
            if (on == instance.Microphone) return;
            if (on && !await Ui.ConfirmAsync(this, "Allow the microphone?",
                    $"Apps in '{instance.Name}' that have Android's microphone permission will be able to hear through your PC's microphone.", "Allow"))
            {
                microphone.IsChecked = false;
                return;
            }

            instance.Microphone = on;
            Save();
        };

        var camera = new ComboBox { MinWidth = 240 };
        string[] cameraNames = ["No camera", "Simulated scene", "This PC's webcam"];
        foreach (var name in cameraNames) camera.Items.Add(name);
        camera.SelectedIndex = (int)instance.Camera;
        camera.SelectionChanged += async (_, _) =>
        {
            var mode = (CameraMode)camera.SelectedIndex;
            if (mode == instance.Camera) return;
            if (mode == CameraMode.Webcam && !await Ui.ConfirmAsync(this, "Allow the webcam?",
                    $"Apps in '{instance.Name}' that have Android's camera permission will be able to see through your PC's webcam.", "Allow"))
            {
                camera.SelectedIndex = (int)instance.Camera;
                return;
            }

            instance.Camera = mode;
            Save();
        };

        var reset = Ui.Button("Reset Android data…", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (!await Ui.ConfirmAsync(this, $"Reset {instance.Name}?",
                    "Every app and file inside it is erased, then Android starts fresh. This cannot be undone.", "Erase and start")) return;
            await AppServices.StopAsync(instance);
            AppServices.Select(instance);
            owner.ShowHome();
            await AppServices.StartAsync(instance, wipeData: true);
        }));

        return Ui.Card(Ui.Column(10,
            Ui.Heading($"{instance.Name}: screen and devices"),
            Ui.Muted("Changes apply the next time this instance starts. Processor, memory and graphics are on the Performance page."),
            Ui.Field("Screen preset", presets),
            Ui.Field("Width (pixels)", width),
            Ui.Field("Height (pixels)", height),
            Ui.Field("Density (dpi)", density),
            Ui.Field("Storage (GB)", Number(instance.StorageGb, 4, 256, v => instance.StorageGb = v ?? 8),
                "Applies when data is first created or reset"),
            Check("Sound output", instance.Audio, on => { instance.Audio = on; Save(); }),
            microphone,
            Ui.Field("Camera", camera),
            Ui.Field("Network", Combo(
                [("Automatic", NetworkMode.Auto), ("Virtual Wi-Fi", NetworkMode.WiFi), ("Simulated mobile data", NetworkMode.MobileData)],
                instance.Network, mode =>
                {
                    instance.Network = mode;
                    instance.WifiFailedOnMachine = null;
                    Save();
                })),
            Ui.Field("DNS servers", Ui.Column(2, dns, dnsError), "Leave empty to use Windows' DNS"),
            Check("Always start from power-off (recommended)", instance.ColdBoot, on => { instance.ColdBoot = on; Save(); }),
            Ui.Wrap(reset)));
    }

    private Control BackupCard(InstanceConfig instance)
    {
        var running = AppServices.IsActive(instance);
        var progress = new ProgressBar { Maximum = 1, IsVisible = false };
        var status = Ui.Muted(running ? "Stop the instance to back up or restore it." : "");

        Button backup = null!, restore = null!;
        backup = Ui.Button("Back up now", () => _ = Ui.GuardAsync(this, async () =>
        {
            _busy = true;
            backup.IsEnabled = restore.IsEnabled = false;
            progress.IsVisible = true;
            try
            {
                var report = new Progress<double>(v => progress.Value = v);
                var file = await AppServices.Instances.BackupAsync(instance, report);
                status.Text = $"Saved data\\backups\\{Path.GetFileName(file)}";
            }
            finally
            {
                _busy = false;
                progress.IsVisible = false;
                backup.IsEnabled = restore.IsEnabled = true;
            }
        }));
        restore = Ui.Button("Restore from a backup…", () => _ = Ui.GuardAsync(this, async () =>
        {
            var files = await Ui.PickFilesAsync(this, "Choose a backup", "NovaDroid backups", "*.novabackup");
            if (files.Count == 0) return;
            if (!await Ui.ConfirmAsync(this, "Restore this backup?",
                    $"The current apps and files in '{instance.Name}' are replaced by the backup.", "Restore")) return;
            _busy = true;
            backup.IsEnabled = restore.IsEnabled = false;
            status.Text = "Restoring…";
            try
            {
                await AppServices.Instances.RestoreAsync(instance, files[0]);
                status.Text = "Restored.";
            }
            finally
            {
                _busy = false;
                backup.IsEnabled = restore.IsEnabled = true;
                if (status.Text == "Restoring…") status.Text = "Not restored.";
            }
        }));
        backup.IsEnabled = restore.IsEnabled = !running;

        return Ui.Card(Ui.Column(10, Ui.Heading($"{instance.Name}: backup and restore"),
            Ui.Muted("A backup is one file holding this instance's data. It contains everything in it, including signed-in accounts, so keep it private."),
            Ui.Wrap(backup, restore, Ui.Button("Open backups folder", () => Ui.OpenFolder(AppServices.Layout.BackupsDir))),
            progress, status));
    }
}
