using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Shapes;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Markup.Xaml;
using Avalonia.Media;
using Avalonia.Platform.Storage;
using Avalonia.Threading;
using NovaDroid.App.Controls;
using NovaDroid.Core;
using NovaDroid.Core.Config;
using NovaDroid.Core.Diagnostics;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Guest;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

public partial class MainWindow : Window
{
    private enum PageId { Home, Apps, Install, Settings, Performance, KeyMapping, Screenshots, Files, Diagnostics, Setup }

    private sealed record NavItem(PageId Id, string Title, string Glyph);

    private static readonly NavItem[] NavItems =
    [
        new(PageId.Home, "Home", ""),
        new(PageId.Apps, "Installed apps", ""),
        new(PageId.Install, "Install APK", ""),
        new(PageId.Settings, "Settings", ""),
        new(PageId.Performance, "Performance", ""),
        new(PageId.KeyMapping, "Keyboard mapping", ""),
        new(PageId.Screenshots, "Screenshots", ""),
        new(PageId.Files, "File sharing", ""),
        new(PageId.Diagnostics, "Diagnostics", ""),
    ];

    private readonly Border _sidebar;
    private readonly Border _toolbar;
    private readonly Border _statusBar;
    private readonly ListBox _nav;
    private readonly ComboBox _instances;
    private readonly DevicePage _device;
    private readonly ContentControl _pageHost;
    private readonly StackPanel _tools;
    private readonly DockPanel _sidebarContent;
    private readonly Control _brandText;
    private readonly Control _instancePanel;
    private readonly List<Control> _navLabels = [];
    private readonly Border _toast;
    private readonly TextBlock _toastText;
    private readonly TextBlock _stateText, _cpuText, _ramText, _fpsText, _netText;
    private readonly Ellipse _stateDot;
    private readonly DispatcherTimer _statsTimer = new() { Interval = TimeSpan.FromSeconds(1) };
    private readonly DispatcherTimer _toastTimer = new() { Interval = TimeSpan.FromSeconds(6) };
    private readonly Dictionary<PageId, Control> _pages = [];
    private Button _power = null!, _mute = null!, _mapping = null!, _fullscreenButton = null!;
    private readonly List<Button> _needsAndroid = [];
    private bool _updatingInstances;
    private bool _closeConfirmed;
    private bool _fullScreen;
    private bool _muted;
    private int _rotation;
    private PageId _current = PageId.Home;

    private TimeSpan _lastCpu;
    private int _lastCpuProcess;
    private long _lastFrames;
    private readonly Stopwatch _statsClock = Stopwatch.StartNew();
    private DateTime _lastNetworkCheck = DateTime.MinValue;
    private bool _networkCheckRunning;
    private bool _online;
    private bool _memoryWarned;

    public MainWindow()
    {
        AvaloniaXamlLoader.Load(this);
        _sidebar = this.FindControl<Border>("Sidebar")!;
        _toolbar = this.FindControl<Border>("Toolbar")!;
        _statusBar = this.FindControl<Border>("StatusBar")!;
        _nav = this.FindControl<ListBox>("Nav")!;
        _instances = this.FindControl<ComboBox>("InstanceBox")!;
        _device = this.FindControl<DevicePage>("Device")!;
        _pageHost = this.FindControl<ContentControl>("PageHost")!;
        _tools = this.FindControl<StackPanel>("ToolPanel")!;
        _sidebarContent = this.FindControl<DockPanel>("SidebarContent")!;
        _brandText = this.FindControl<TextBlock>("BrandText")!;
        _instancePanel = this.FindControl<StackPanel>("InstancePanel")!;
        _toast = this.FindControl<Border>("ToastPanel")!;
        _toastText = this.FindControl<TextBlock>("ToastText")!;
        _stateText = this.FindControl<TextBlock>("StateText")!;
        _cpuText = this.FindControl<TextBlock>("CpuText")!;
        _ramText = this.FindControl<TextBlock>("RamText")!;
        _fpsText = this.FindControl<TextBlock>("FpsText")!;
        _netText = this.FindControl<TextBlock>("NetText")!;
        _stateDot = this.FindControl<Ellipse>("StateDot")!;

        BuildNavigation();
        BuildToolbar();

        _device.Owner = this;
        _instances.SelectionChanged += (_, _) =>
        {
            if (_updatingInstances || _instances.SelectedItem is not ComboBoxItem { Tag: InstanceConfig instance }) return;
            AppServices.Select(instance);
            if (_current != PageId.Home) Navigate(_current);
        };

        AppServices.StateChanged += OnStateChanged;
        AppServices.Notice += OnNotice;
        _statsTimer.Tick += (_, _) => UpdateStats();
        _statsTimer.Start();
        _toastTimer.Tick += (_, _) => { _toast.IsVisible = false; _toastTimer.Stop(); };

        AddHandler(KeyDownEvent, OnWindowKeyDown, RoutingStrategies.Tunnel);
        DragDrop.SetAllowDrop(this, true);
        AddHandler(DragDrop.DragOverEvent, OnDragOver);
        AddHandler(DragDrop.DropEvent, OnDrop);
        Opened += async (_, _) => await OnOpenedAsync();
        Refresh();
    }

    private async Task OnOpenedAsync()
    {
        if (AppServices.NeedsSetup)
        {
            Navigate(PageId.Setup);
            return;
        }

        foreach (var warning in AppServices.Layout.LocationWarnings()) Toast(warning);
        if (AppServices.Settings.StartAndroidOnLaunch && AppServices.Selected is { } instance)
            await Ui.GuardAsync(this, () => AppServices.StartAsync(instance));
    }

    // ---- navigation ----

    private void BuildNavigation()
    {
        foreach (var item in NavItems)
        {
            var label = new TextBlock { Text = item.Title };
            _navLabels.Add(label);
            var entry = new ListBoxItem { Tag = item.Id, Content = Ui.Row(12, Ui.Icon(item.Glyph), label) };
            ToolTip.SetTip(entry, item.Title);
            Avalonia.Automation.AutomationProperties.SetName(entry, item.Title);
            _nav.Items.Add(entry);
        }
        _nav.SelectedIndex = 0;
        _nav.SelectionChanged += (_, _) =>
        {
            if (_nav.SelectedItem is ListBoxItem { Tag: PageId id } && id != _current) Navigate(id);
        };
    }

    private void Navigate(PageId id)
    {
        if (id != PageId.Setup && AppServices.NeedsSetup && id is not (PageId.Diagnostics or PageId.Settings)) id = PageId.Setup;
        _current = id;
        var index = Array.FindIndex(NavItems, n => n.Id == id);
        if (index >= 0) _nav.SelectedIndex = index;
        UpdateSidebar();

        var home = id == PageId.Home;
        _device.IsVisible = home;
        _pageHost.IsVisible = !home;
        _device.SetShown(home);
        if (home)
        {
            _pageHost.Content = null;
            _device.Activated();
            return;
        }

        if (!_pages.TryGetValue(id, out var page))
        {
            page = id switch
            {
                PageId.Apps => new AppsPage(),
                PageId.Install => new InstallPage(),
                PageId.Settings => new SettingsPage(this),
                PageId.Performance => new PerformancePage(),
                PageId.KeyMapping => new KeyMappingPage(_device),
                PageId.Screenshots => new ScreenshotsPage(),
                PageId.Files => new FilesPage(),
                PageId.Diagnostics => new DiagnosticsPage(),
                _ => new SetupPage(this),
            };
            _pages[id] = page;
        }

        page.Classes.Set("fade", true);
        _pageHost.Content = page;
        (page as IPage)?.Activated();
    }

    /// <summary>While Android is on screen the menu shrinks to icons, leaving the room to Android.</summary>
    private void UpdateSidebar()
    {
        var compact = _current == PageId.Home && AppServices.Current?.State == EmulatorState.Running;
        _sidebar.Width = compact ? 58 : 214;
        _sidebarContent.Margin = new Avalonia.Thickness(compact ? 6 : 10, 14);
        _brandText.IsVisible = !compact;
        _instancePanel.IsVisible = !compact;
        foreach (var label in _navLabels) label.IsVisible = !compact;
    }

    public void ShowHome() => Navigate(PageId.Home);
    public void ShowSetup() => Navigate(PageId.Setup);
    public void ShowInstall(IReadOnlyList<string> files)
    {
        Navigate(PageId.Install);
        if (_pages[PageId.Install] is InstallPage page) page.Enqueue(files);
    }

    // ---- toolbar ----

    private void BuildToolbar()
    {
        Button Tool(string glyph, string tip, Func<Task> action, bool needsAndroid = true)
        {
            var button = new Button { Content = Ui.Icon(glyph), Classes = { "tool" } };
            ToolTip.SetTip(button, tip);
            Avalonia.Automation.AutomationProperties.SetName(button, tip);
            button.Click += async (_, _) => await Ui.GuardAsync(this, action);
            _tools.Children.Add(button);
            if (needsAndroid) _needsAndroid.Add(button);
            return button;
        }

        void Divider() => _tools.Children.Add(new Border
        {
            Width = 22,
            Height = 1,
            Margin = new Avalonia.Thickness(6, 5),
            [!Border.BackgroundProperty] = this.GetResourceObservable("NovaStroke").ToBinding(),
        });

        Task Key(string key)
        {
            AppServices.Current?.Control?.KeyPress(key);
            return Task.CompletedTask;
        }

        _power = Tool("", "Start or stop Android", TogglePowerAsync, needsAndroid: false);
        Tool("", "Restart Android", RestartAsync);
        Divider();
        Tool("", "Back", () => Key("GoBack"));
        Tool("", "Home", () => Key("GoHome"));
        Tool("", "Recent apps", () => Key("AppSwitch"));
        Divider();
        Tool("", "Rotate screen", async () =>
        {
            if (AppServices.Current?.Control is { } control)
            {
                _rotation = _rotation == 0 ? 1 : 0;
                await control.SetRotationAsync(_rotation);
            }
        });
        Tool("", "Volume down", () => Key("AudioVolumeDown"));
        Tool("", "Volume up", () => Key("AudioVolumeUp"));
        _mute = Tool("", "Mute Android sound", () =>
        {
            if (AppServices.Current?.EngineProcess is { } engine)
            {
                if (!AudioSessions.SetMute(engine.Id, !_muted)) Toast("Android has not played any sound yet.");
                else
                {
                    _muted = !_muted;
                    _mute.Classes.Set("on", _muted);
                }
            }

            return Task.CompletedTask;
        });
        Divider();
        _mapping = Tool("", "Keyboard mapping on/off (F12)", () => { _device.ToggleMapping(); return Task.CompletedTask; });
        _fullscreenButton = Tool("", "Full screen (F11)", () => { SetFullScreen(!_fullScreen); return Task.CompletedTask; });
        Tool("", "Take screenshot", TakeScreenshotAsync);
        Tool("", "Settings", () => { Navigate(PageId.Settings); return Task.CompletedTask; }, needsAndroid: false);
    }

    public void MappingChanged(bool on) => _mapping.Classes.Set("on", on);

    private async Task TogglePowerAsync()
    {
        var instance = AppServices.Selected;
        if (instance is null || AppServices.NeedsSetup)
        {
            ShowSetup();
            return;
        }

        if (AppServices.IsActive(instance)) await AppServices.StopAsync(instance);
        else
        {
            Navigate(PageId.Home);
            await AppServices.StartAsync(instance);
        }
    }

    private async Task RestartAsync()
    {
        var instance = AppServices.Selected;
        if (instance is null) return;
        Navigate(PageId.Home);
        await AppServices.StopAsync(instance);
        await AppServices.StartAsync(instance);
    }

    public async Task TakeScreenshotAsync()
    {
        if (AppServices.Current?.Control is not { } control) return;
        var png = await control.ScreenshotPngAsync();
        var file = System.IO.Path.Combine(AppServices.Layout.ScreenshotsDir, $"nova-{DateTime.Now:yyyyMMdd-HHmmss-fff}.png");
        await File.WriteAllBytesAsync(file, png);
        Toast($"Screenshot saved: data\\screenshots\\{System.IO.Path.GetFileName(file)}");
    }

    public void SetFullScreen(bool fullScreen)
    {
        if (fullScreen == _fullScreen) return;
        _fullScreen = fullScreen;
        if (fullScreen) Navigate(PageId.Home);
        _sidebar.IsVisible = !fullScreen;
        _toolbar.IsVisible = !fullScreen;
        _statusBar.IsVisible = !fullScreen;
        WindowState = fullScreen ? WindowState.FullScreen : WindowState.Normal;
        _fullscreenButton.Classes.Set("on", fullScreen);
        if (fullScreen) Toast("Press F11 to leave full screen.");
    }

    private void OnWindowKeyDown(object? sender, KeyEventArgs e)
    {
        if (e.Key == Key.F11)
        {
            SetFullScreen(!_fullScreen);
            e.Handled = true;
        }
        else if (e.Key == Key.F12 && _current == PageId.Home)
        {
            _device.ToggleMapping();
            e.Handled = true;
        }
    }

    // ---- drag and drop ----

    private void OnDragOver(object? sender, DragEventArgs e) =>
        e.DragEffects = e.DataTransfer.Contains(DataFormat.File) ? DragDropEffects.Copy : DragDropEffects.None;

    private async void OnDrop(object? sender, DragEventArgs e)
    {
        var files = e.DataTransfer.TryGetFiles()?.Select(f => f.TryGetLocalPath()).OfType<string>().Where(File.Exists).ToList();
        if (files is null || files.Count == 0) return;

        var apps = files.Where(f => f.EndsWith(".apk", StringComparison.OrdinalIgnoreCase) || ApkInspector.IsBundle(f)).ToList();
        if (apps.Count > 0)
        {
            ShowInstall(apps);
            return;
        }

        await Ui.GuardAsync(this, async () =>
        {
            if (AppServices.Current is not { State: EmulatorState.Running, Adb: { } adb })
                throw new NovaDroidException("Start Android before dropping files onto it.");
            Toast($"Copying {files.Count} file(s) to Android…");
            await new FileSharing(adb).SendAsync(files);
            Toast($"{files.Count} file(s) copied to Android's Download folder.");
        });
    }

    // ---- state ----

    private void OnStateChanged() => Dispatcher.UIThread.Post(Refresh);

    private void OnNotice(string text) => Dispatcher.UIThread.Post(() => Toast(text));

    public void Toast(string text)
    {
        _toastText.Text = text;
        _toast.IsVisible = true;
        _toastTimer.Stop();
        _toastTimer.Start();
    }

    public void ShowError(Exception exception) => Toast($"Something went wrong: {exception.Message} (details are in the logs folder)");

    private void Refresh()
    {
        _updatingInstances = true;
        _instances.Items.Clear();
        var selected = AppServices.Selected;
        foreach (var instance in AppServices.Instances.Instances)
        {
            var running = AppServices.IsActive(instance) ? "● " : "";
            var item = new ComboBoxItem { Content = running + instance.Name, Tag = instance };
            _instances.Items.Add(item);
            if (instance == selected) _instances.SelectedItem = item;
        }

        _updatingInstances = false;

        var session = AppServices.Current;
        var state = session?.State ?? EmulatorState.Stopped;
        (_stateText.Text, var color) = state switch
        {
            EmulatorState.Running => ($"Android {session!.Image.AndroidRelease} is running", "NovaGood"),
            EmulatorState.Starting or EmulatorState.Booting => (EngineArguments.StageText(session!.Stage), "NovaWarn"),
            EmulatorState.Stopping => ("Shutting down", "NovaWarn"),
            EmulatorState.Failed => ("Android stopped with an error", "NovaBad"),
            _ => ("Android is off", "NovaMuted"),
        };
        if (this.TryFindResource(color, ActualThemeVariant, out var brush) && brush is IBrush fill) _stateDot.Fill = fill;

        var runningNow = state == EmulatorState.Running;
        foreach (var button in _needsAndroid) button.IsEnabled = runningNow || button == _fullscreenButton;
        _power.Classes.Set("on", state is EmulatorState.Running or EmulatorState.Booting or EmulatorState.Starting);
        if (!runningNow)
        {
            _rotation = 0;
            _muted = false;
            _mute.Classes.Set("on", false);
            _netText.Text = "Internet —";
            _lastNetworkCheck = DateTime.MinValue;
            _online = false;
        }

        UpdateSidebar();
        _device.Refresh();
        (_pageHost.Content as IPage)?.Activated();
    }

    private void UpdateStats()
    {
        var elapsed = _statsClock.Elapsed;
        _statsClock.Restart();
        var session = AppServices.Current;
        var engine = session?.EngineProcess;
        if (session is null || engine is null)
        {
            _cpuText.Text = "CPU —";
            _ramText.Text = "RAM —";
            _fpsText.Text = "FPS —";
            _lastCpuProcess = 0;
            return;
        }

        try
        {
            engine.Refresh();
            var cpu = engine.TotalProcessorTime;
            if (engine.Id == _lastCpuProcess && elapsed > TimeSpan.Zero)
            {
                var share = (cpu - _lastCpu).TotalSeconds / elapsed.TotalSeconds / Environment.ProcessorCount;
                _cpuText.Text = $"CPU {Math.Clamp(share, 0, 1):P0}";
            }

            _lastCpu = cpu;
            _lastCpuProcess = engine.Id;
            _ramText.Text = $"RAM {engine.WorkingSet64 / 1e9:0.0} GB";
        }
        catch (InvalidOperationException)
        {
            return;
        }

        var frames = _device.FramesReceived;
        _fpsText.Text = _device.IsVisible && frames >= _lastFrames
            ? $"FPS {(frames - _lastFrames) / Math.Max(0.1, elapsed.TotalSeconds):0}"
            : "FPS —";
        _lastFrames = frames;

        var available = HostInfo.Memory().AvailableMb;
        if (available > 0 && available < 700 && !_memoryWarned)
        {
            _memoryWarned = true;
            Toast("Windows is running low on memory. Close other programs or lower this instance's RAM.");
        }
        else if (available > 1500) _memoryWarned = false;

        // Right after boot Android needs a few seconds to validate its connection, so look again soon until it does.
        var interval = _online ? TimeSpan.FromSeconds(15) : TimeSpan.FromSeconds(4);
        if (session.State == EmulatorState.Running && !_networkCheckRunning && DateTime.UtcNow - _lastNetworkCheck > interval)
            _ = CheckNetworkAsync(session);
    }

    private async Task CheckNetworkAsync(EmulatorSession session)
    {
        if (session.Adb is not { } adb) return;
        _networkCheckRunning = true;
        try
        {
            _online = await NetworkDiagnostics.IsValidatedAsync(adb);
            _netText.Text = _online ? "Internet connected" : "Internet not connected";
        }
        catch (Exception ex) when (ex is NovaDroidException or IOException or System.ComponentModel.Win32Exception)
        {
            Log.Debug("network", ex.Message);
        }
        finally
        {
            _networkCheckRunning = false;
            _lastNetworkCheck = DateTime.UtcNow;
        }
    }

    protected override async void OnClosing(WindowClosingEventArgs e)
    {
        base.OnClosing(e);
        if (_closeConfirmed || !AppServices.AnyRunning) return;
        e.Cancel = true;
        this.FindControl<Border>("ClosingOverlay")!.IsVisible = true;
        _statsTimer.Stop();
        _device.SetShown(false);
        try
        {
            await AppServices.StopAllAsync();
        }
        catch (Exception ex)
        {
            Log.Warn("app", "Shutdown on close failed", ex);
        }

        _closeConfirmed = true;
        Close();
    }
}
