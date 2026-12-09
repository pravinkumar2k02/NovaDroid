using Avalonia.Controls;
using NovaDroid.App.Controls;
using NovaDroid.Core.Config;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Hardware;

namespace NovaDroid.App.Views;

/// <summary>Profile, processor, memory and graphics for the selected instance.</summary>
public sealed class PerformancePage : UserControl, IPage
{
    private string _key = "";
    private readonly StackPanel _plan = Ui.Column(4);

    public void Activated()
    {
        AppServices.RefreshHost();
        var instance = AppServices.Selected;
        var session = AppServices.Current;
        var key = $"{instance?.Id}|{session?.State}";
        if (key == _key && Content is not null)
        {
            if (instance is not null) UpdatePlan(instance);
            return;
        }

        _key = key;
        Build(instance, session);
    }

    private void Build(InstanceConfig? instance, EmulatorSession? session)
    {
        var host = AppServices.Host;
        var pc = Ui.Card(Ui.Column(4, Ui.Heading("This PC"),
            Ui.Body($"{host.CpuName} · {host.LogicalProcessors} threads"),
            Ui.Body($"{host.TotalRamMb / 1024.0:0.#} GB RAM ({host.AvailableRamMb / 1024.0:0.#} GB free now)"),
            Ui.Body(string.Join(", ", host.Gpus)),
            Ui.Body(HostInfo.DescribeVirtualization(host.Virtualization)),
            Ui.Muted($"Recommended profile: {PerformancePlanner.Recommend(host)}")));

        if (instance is null)
        {
            Content = Ui.Page("Performance", null, pc, Ui.Muted("Finish setup to configure an instance."));
            return;
        }

        void Save()
        {
            AppServices.Instances.Save();
            UpdatePlan(instance);
        }

        var profile = new ComboBox { MinWidth = 260 };
        string[] profiles = ["Automatic (recommended)", "Low · 2 cores, 2 GB, 540p", "Balanced · up to 4 cores, 3 GB, 720p", "High · up to 8 cores, 6 GB, 1080p"];
        foreach (var text in profiles) profile.Items.Add(text);
        profile.SelectedIndex = (int)instance.Profile;
        profile.SelectionChanged += (_, _) => { instance.Profile = (PerformanceProfile)profile.SelectedIndex; Save(); };

        NumericUpDown Number(int? value, int minimum, int maximum, int step, Action<int?> changed)
        {
            var box = new NumericUpDown
            {
                Minimum = minimum, Maximum = maximum, Increment = step, FormatString = "0", Width = 160,
                Value = value, PlaceholderText = "profile",
            };
            box.ValueChanged += (_, e) => { changed(e.NewValue is { } number ? (int)number : null); Save(); };
            return box;
        }

        var cores = Number(instance.CpuCores, 1, PerformancePlanner.MaxCores(host), 1, v => instance.CpuCores = v);
        var ram = Number(instance.RamMb, PerformancePlanner.MinimumRamMb, PerformancePlanner.MaxRamMb(host), 512, v => instance.RamMb = v);

        var graphics = new ComboBox { MinWidth = 260 };
        string[] modes = ["Automatic", "Hardware (this PC's GPU)", "Software (slower, most compatible)"];
        foreach (var text in modes) graphics.Items.Add(text);
        graphics.SelectedIndex = (int)instance.Gpu;
        graphics.SelectionChanged += (_, _) => { instance.Gpu = (GpuMode)graphics.SelectedIndex; Save(); };

        var acceleration = new CheckBox { Content = "Hardware virtualization (turn off only if this PC has none)", IsChecked = instance.HardwareAcceleration };
        acceleration.IsCheckedChanged += (_, _) => { instance.HardwareAcceleration = acceleration.IsChecked == true; Save(); };

        var settings = Ui.Card(Ui.Column(10, Ui.Heading(instance.Name),
            Ui.Field("Profile", profile),
            Ui.Field("Processor cores", cores, "Empty follows the profile"),
            Ui.Field("Memory (MB)", ram, "Empty follows the profile"),
            Ui.Field("Graphics", graphics),
            acceleration,
            Ui.Wrap(Ui.Button("Use profile values", () =>
            {
                cores.Value = null;
                ram.Value = null;
            }))));

        var current = Ui.Card(Ui.Column(6, Ui.Heading("Next start"), _plan));
        UpdatePlan(instance);

        Control? running = null;
        if (session is { State: EmulatorState.Running })
            running = Ui.Card(Ui.Column(4, Ui.Heading("Running now"),
                Ui.Body($"{session.Hardware.CpuCores} cores, {session.Hardware.RamMb} MB, {session.Hardware.Width}×{session.Hardware.Height}"),
                Ui.Body(session.UsingHardwareGraphics ? "Graphics: this PC's GPU" : "Graphics: software rendering"),
                session.GraphicsDescription is { } description ? Ui.Muted(description) : null,
                Ui.Body(session.Accelerated ? "Hardware virtualization: on" : "Hardware virtualization: off (very slow)"),
                Ui.Body(session.UsingWifi ? "Network: virtual Wi-Fi" : "Network: simulated mobile data"),
                session.BootDuration is { } boot ? Ui.Muted($"Last boot took {boot.TotalSeconds:0} seconds") : null));

        Content = Ui.Page("Performance", "Applies the next time the instance starts.", pc, settings, current, running);
    }

    private void UpdatePlan(InstanceConfig instance)
    {
        var hardware = PerformancePlanner.Plan(instance, AppServices.Host);
        _plan.Children.Clear();
        _plan.Children.Add(Ui.Body($"{hardware.CpuCores} cores, {hardware.RamMb} MB memory, {hardware.Width}×{hardware.Height} at {hardware.Density} dpi"));
        foreach (var warning in PerformancePlanner.Warnings(hardware, AppServices.Host)) _plan.Children.Add(Ui.Muted("• " + warning));
    }
}
