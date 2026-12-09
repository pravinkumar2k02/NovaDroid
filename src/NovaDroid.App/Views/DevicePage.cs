using System.Runtime.InteropServices;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Input.Platform;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Threading;
using NovaDroid.App.Controls;
using NovaDroid.Core.Config;
using NovaDroid.Core.Control;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Input;
using NovaDroid.Core.Logging;

namespace NovaDroid.App.Views;

/// <summary>The Home page: the live Android screen, or the reason there is none.</summary>
public sealed class DevicePage : UserControl, IPage
{
    private const int FingerSlots = 10;

    private readonly AndroidScreen _screen = new();
    private readonly Border _overlay;
    private readonly Border _badge;
    private readonly TextBlock _badgeText;
    private readonly DispatcherTimer _clock = new() { Interval = TimeSpan.FromSeconds(1) };
    private readonly Dictionary<int, (int Finger, TouchPoint Last)> _pointers = [];

    private FrameStream? _frames;
    private EmulatorSession? _streaming;
    private EmulatorSession? _prepared;
    private EmulatorSession? _booting;
    private DateTime _bootStarted;
    private TextBlock? _elapsed;
    private string _overlayKey = "";
    private bool _shown = true;
    private KeyMapEngine? _mapping;
    private Point _lookCentre;
    private PixelPoint _lookCentreOnScreen;
    private CancellationTokenSource? _clipboardWatch;
    private string _lastClipboard = "";
    private ScrollGesture? _scroll;
    // The finger is lifted once the wheel has rested, so Android does not read it as a fling.
    private readonly DispatcherTimer _scrollEnd = new() { Interval = TimeSpan.FromMilliseconds(180) };

    public DevicePage()
    {
        _overlay = new Border
        {
            Classes = { "card" },
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            Width = 460,
            Margin = new Thickness(24),
            Padding = new Thickness(24),
        };
        _badgeText = new TextBlock { FontSize = 12, Foreground = Brushes.White };
        _badge = new Border
        {
            Background = new SolidColorBrush(Color.Parse("#C07C5CFF")),
            CornerRadius = new CornerRadius(8),
            Padding = new Thickness(10, 5),
            Margin = new Thickness(10),
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
            Child = _badgeText,
            IsVisible = false,
            IsHitTestVisible = false,
        };
        Content = new Panel { Children = { _screen, _badge, new ScrollViewer { Content = _overlay } } };

        _screen.PointerPressed += OnPointerPressed;
        _screen.PointerMoved += OnPointerMoved;
        _screen.PointerReleased += (_, e) => LiftPointer(e.Pointer.Id);
        _screen.PointerCaptureLost += (_, e) => LiftPointer(e.Pointer.Id);
        _screen.PointerWheelChanged += OnWheel;
        _screen.KeyDown += OnKeyDown;
        _screen.KeyUp += OnKeyUp;
        _screen.TextInput += OnTextInput;
        _screen.LostFocus += (_, _) => ReleaseInput();
        _clock.Tick += (_, _) => UpdateElapsed();
        _scrollEnd.Tick += (_, _) => EndScroll();
    }

    public MainWindow? Owner { get; set; }

    public long FramesReceived => _frames?.FramesReceived ?? 0;

    public static string KeyMapFile(InstanceConfig instance) =>
        Path.Combine(AppServices.Layout.KeyMapsDir, instance.Id + ".json");

    private EmulatorSession? Running =>
        AppServices.Current is { State: EmulatorState.Running, Control: not null } session ? session : null;

    public void SetShown(bool shown)
    {
        _shown = shown;
        if (!shown) ReleaseInput();
        Refresh();
    }

    public void Activated()
    {
        Refresh();
        if (Running is not null) Dispatcher.UIThread.Post(() => _screen.Focus());
    }

    public void Refresh()
    {
        var session = AppServices.Current;

        if (_shown && Running is { } running)
        {
            if (!ReferenceEquals(running, _streaming)) StartStream(running);
        }
        else StopStream();

        if (Running is { } ready && !ReferenceEquals(ready, _prepared)) Prepare(ready);
        if (_prepared is not null && (_prepared.State != EmulatorState.Running || !ReferenceEquals(_prepared, session)))
        {
            // The instance stopped or another one was selected.
            _clipboardWatch?.Cancel();
            _clipboardWatch = null;
            _prepared = null;
            SetMapping(null);
        }

        UpdateOverlay(session);
    }

    // ---- display ----

    private void StartStream(EmulatorSession session)
    {
        StopStream();
        _streaming = session;
        _frames = new FrameStream(session.Control!, Path.Combine(AppServices.Layout.EngineTempDir, $"screen-{session.Instance.Id}.raw"));
        _frames.Start(session.Hardware.Width, session.Hardware.Height, _screen.Push);
    }

    private void StopStream()
    {
        _frames?.Dispose();
        _frames = null;
        if (_streaming is not null && _streaming.State != EmulatorState.Running) _screen.Clear();
        _streaming = null;
    }

    private void Prepare(EmulatorSession session)
    {
        _prepared = session;
        _ = ApplyGuestDefaultsAsync(session);
        _clipboardWatch?.Cancel();
        _clipboardWatch = new CancellationTokenSource();
        _ = WatchClipboardAsync(session, _clipboardWatch.Token);
        if (_shown) Dispatcher.UIThread.Post(() => _screen.Focus());
    }

    private static async Task ApplyGuestDefaultsAsync(EmulatorSession session)
    {
        try
        {
            // Lets the Rotate button turn apps that follow the device's orientation.
            if (session.Adb is { } adb) await Task.Run(() => adb.ShellAsync("settings put system accelerometer_rotation 1"));
        }
        catch (Exception ex)
        {
            Log.Warn("display", "Auto-rotate could not be enabled", ex);
        }
    }

    /// <summary>Copies text copied inside Android to the Windows clipboard, when sharing is on.</summary>
    private async Task WatchClipboardAsync(EmulatorSession session, CancellationToken ct)
    {
        try
        {
            if (session.Control is not { } control) return;
            await foreach (var text in control.ClipboardChangesAsync(ct))
            {
                if (!AppServices.Settings.ShareClipboard || text.Length == 0 || text == _lastClipboard) continue;
                _lastClipboard = text;
                if (TopLevel.GetTopLevel(this)?.Clipboard is { } clipboard) await clipboard.SetTextAsync(text);
            }
        }
        catch (Exception ex)
        {
            if (!ct.IsCancellationRequested) Log.Debug("clipboard", ex.Message);
        }
    }

    // ---- overlay ----

    private void UpdateOverlay(EmulatorSession? session)
    {
        var state = session?.State ?? EmulatorState.Stopped;
        var instance = AppServices.Selected;
        if (state is EmulatorState.Starting or EmulatorState.Booting && !ReferenceEquals(session, _booting))
        {
            _booting = session;
            _bootStarted = DateTime.UtcNow;
        }
        else if (state is not (EmulatorState.Starting or EmulatorState.Booting)) _booting = null;

        _overlay.Parent!.SetValue(IsVisibleProperty, state != EmulatorState.Running);
        if (state is EmulatorState.Starting or EmulatorState.Booting) _clock.Start();
        else _clock.Stop();

        // Rebuilding only on real changes keeps the progress animation smooth.
        var key = $"{state}|{session?.Stage}|{instance?.Id}|{AppServices.NeedsSetup}|{session?.FailureMessage}";
        if (key == _overlayKey) return;
        _overlayKey = key;
        _elapsed = null;
        if (state == EmulatorState.Running)
        {
            _overlay.Child = null;
            return;
        }

        _screen.Clear();
        _overlay.Child = state switch
        {
            EmulatorState.Starting or EmulatorState.Booting => BootingView(session!),
            EmulatorState.Stopping => Ui.Column(14, Ui.Heading("Shutting down"),
                new ProgressBar { IsIndeterminate = true }, Ui.Muted("Android is closing its files.")),
            EmulatorState.Failed => FailedView(session!),
            _ => OffView(instance),
        };
        UpdateElapsed();
    }

    private Control OffView(InstanceConfig? instance)
    {
        if (instance is null || AppServices.NeedsSetup)
            return Ui.Column(12, Ui.Heading("Finish setting up"),
                Ui.Body("NovaDroid needs to download the Android engine and a system image into this folder."),
                Ui.Button("Open setup", () => Owner?.ShowSetup(), accent: true));

        var image = AppServices.ImageFor(instance);
        var hardware = PerformancePlanner.Plan(instance, AppServices.Host);
        var column = Ui.Column(10,
            Ui.Heading(instance.Name),
            Ui.Muted(image?.DisplayName ?? "System image not installed"),
            Ui.Muted($"{hardware.Profile} profile · {hardware.CpuCores} cores · {hardware.RamMb / 1024.0:0.#} GB RAM · {hardware.Width}×{hardware.Height}"));
        foreach (var warning in PerformancePlanner.Warnings(hardware, AppServices.Host))
            column.Children.Add(new TextBlock { Text = warning, TextWrapping = TextWrapping.Wrap, [!TextBlock.ForegroundProperty] = this.GetResourceObservable("NovaWarn").ToBinding() });
        if (AppServices.Host.Virtualization != VirtualizationState.Available && instance.HardwareAcceleration)
            column.Children.Add(Ui.Body(HostInfo.DescribeVirtualization(AppServices.Host.Virtualization)));

        var start = Ui.Button("Start Android", () => _ = Ui.GuardAsync(this, () => AppServices.StartAsync(instance)), accent: true);
        start.IsEnabled = image is not null;
        column.Children.Add(start);
        return column;
    }

    private Control BootingView(EmulatorSession session)
    {
        var stages = Ui.Column(6);
        foreach (var stage in Enum.GetValues<BootStage>())
        {
            var done = stage < session.Stage;
            var current = stage == session.Stage;
            var line = new TextBlock
            {
                Text = $"{(done ? "✓" : current ? "●" : "○")}  {EngineArguments.StageText(stage)}",
                FontWeight = current ? FontWeight.SemiBold : FontWeight.Normal,
                Opacity = done || current ? 1 : 0.5,
            };
            stages.Children.Add(line);
        }

        _elapsed = Ui.Muted("");
        return Ui.Column(14,
            Ui.Heading($"Starting {session.Instance.Name}"),
            new ProgressBar { IsIndeterminate = true },
            stages,
            _elapsed,
            Ui.Muted("The first start after setup or a data reset takes several minutes while Android prepares itself."),
            Ui.Button("Cancel", () => _ = Ui.GuardAsync(this, () => AppServices.StopAsync(session.Instance))));
    }

    private Control FailedView(EmulatorSession session)
    {
        var instance = session.Instance;
        var retry = Ui.Button("Try again", () => _ = Ui.GuardAsync(this, () => AppServices.StartAsync(instance)), accent: true);
        var logs = Ui.Button("Open logs folder", () => Ui.OpenFolder(AppServices.Layout.LogsDir));
        var reset = Ui.Button("Reset Android data", () => _ = Ui.GuardAsync(this, async () =>
        {
            if (await Ui.ConfirmAsync(this, "Reset Android data?",
                    $"Every app and file inside '{instance.Name}' will be erased. This cannot be undone.", "Erase and start"))
                await AppServices.StartAsync(instance, wipeData: true);
        }));
        return Ui.Column(14,
            Ui.Heading("Android could not run"),
            new ScrollViewer { MaxHeight = 220, Content = Ui.Body(session.FailureMessage ?? "No details were reported.") },
            Ui.Wrap(retry, logs, reset));
    }

    private void UpdateElapsed()
    {
        if (_elapsed is null || _booting is null) return;
        var time = DateTime.UtcNow - _bootStarted;
        _elapsed.Text = $"Elapsed {(int)time.TotalMinutes}:{time.Seconds:00}";
    }

    // ---- pointer ----

    private void Send(EmulatorSession session, TouchPoint picturePoint) =>
        session.Control?.Touch(ScreenMapper.ToPanel(picturePoint, _screen.PictureRotation, session.Hardware.Width, session.Hardware.Height));

    private void OnPointerPressed(object? sender, PointerPressedEventArgs e)
    {
        _screen.Focus();
        if (Running is not { Control: { } control } session) return;
        e.Handled = true;
        if (_mapping is { MouseLookActive: true }) return;

        var point = e.GetCurrentPoint(_screen);
        if (e.Pointer.Type == PointerType.Mouse)
        {
            if (point.Properties.IsRightButtonPressed) { control.KeyPress("GoBack"); return; }
            if (point.Properties.IsMiddleButtonPressed) { control.KeyPress("GoHome"); return; }
            if (!point.Properties.IsLeftButtonPressed) return;
        }

        if (!_screen.TryMap(point.Position, out var x, out var y) || _pointers.ContainsKey(e.Pointer.Id)) return;
        var finger = FreeFinger();
        if (finger < 0) return;
        var touch = new TouchPoint(finger, x, y, true);
        _pointers[e.Pointer.Id] = (finger, touch);
        Send(session, touch);
    }

    /// <summary>Key map bindings use the low finger numbers, so pointers take the high ones while mapping.</summary>
    private int FreeFinger()
    {
        var used = _pointers.Values.Select(p => p.Finger).ToHashSet();
        if (_scroll is { Active: true }) EndScroll();
        if (_mapping is null)
        {
            for (var i = 0; i < FingerSlots; i++)
                if (!used.Contains(i)) return i;
        }
        else
        {
            for (var i = FingerSlots - 2; i >= _mapping.Profile.Bindings.Count; i--)
                if (!used.Contains(i)) return i;
        }

        return -1;
    }

    private void OnPointerMoved(object? sender, PointerEventArgs e)
    {
        if (Running is not { } session) return;
        if (_mapping is { MouseLookActive: true } mapping)
        {
            var position = e.GetPosition(_screen);
            var dx = position.X - _lookCentre.X;
            var dy = position.Y - _lookCentre.Y;
            var area = _screen.PictureArea();
            if ((Math.Abs(dx) < 1 && Math.Abs(dy) < 1) || area.Width <= 0) return;
            mapping.MouseMove(dx / area.Width, dy / area.Height);
            SetCursorPos(_lookCentreOnScreen.X, _lookCentreOnScreen.Y);
            return;
        }

        if (!_pointers.TryGetValue(e.Pointer.Id, out var active)) return;
        _screen.TryMap(e.GetPosition(_screen), out var x, out var y);
        if (x == active.Last.X && y == active.Last.Y) return;
        var touch = new TouchPoint(active.Finger, x, y, true);
        _pointers[e.Pointer.Id] = (active.Finger, touch);
        Send(session, touch);
    }

    private void LiftPointer(int pointerId)
    {
        if (!_pointers.Remove(pointerId, out var active)) return;
        if (Running is { } session) Send(session, active.Last with { Down = false });
    }

    private void OnWheel(object? sender, PointerWheelEventArgs e)
    {
        if (Running is not { } session || _mapping is { MouseLookActive: true }) return;
        e.Handled = true;
        if (!_screen.TryMap(e.GetPosition(_screen), out var x, out var y)) return;
        if (_scroll is null)
        {
            var finger = FreeFinger();
            if (finger < 0) return;
            _scroll = new ScrollGesture(finger, point => Send(session, point));
        }

        _scroll.Scroll(x, y, e.Delta.X, e.Delta.Y, _screen.PictureSize.Width, _screen.PictureSize.Height);
        _scrollEnd.Stop();
        _scrollEnd.Start();
    }

    private void EndScroll()
    {
        _scrollEnd.Stop();
        _scroll?.End();
        _scroll = null;
    }

    // ---- keyboard ----

    private void OnKeyDown(object? sender, KeyEventArgs e)
    {
        if (Running is not { Control: { } control }) return;

        if (_mapping is { } mapping)
        {
            var name = e.Key.ToString();
            var look = mapping.Profile.MouseLook;
            if (mapping.MouseLookActive && (e.Key == Key.Escape || name == look.ToggleKey))
            {
                StopMouseLook();
                e.Handled = true;
                return;
            }

            if (look.Enabled && name == look.ToggleKey)
            {
                StartMouseLook();
                e.Handled = true;
                return;
            }

            if ((e.KeyModifiers & (KeyModifiers.Control | KeyModifiers.Alt | KeyModifiers.Meta)) == 0 && mapping.KeyDown(name))
            {
                e.Handled = true;
                return;
            }
        }

        // Alt and Windows combinations belong to Windows.
        if ((e.KeyModifiers & (KeyModifiers.Alt | KeyModifiers.Meta)) != 0) return;

        if (e.KeyModifiers.HasFlag(KeyModifiers.Control))
        {
            if (e.Key == Key.V)
            {
                e.Handled = true;
                _ = PasteAsync(control);
                return;
            }

            var letter = e.Key switch { Key.A => "a", Key.C => "c", Key.X => "x", Key.Z => "z", Key.Y => "y", _ => null };
            if (letter is null) return;
            control.Key("Control", true);
            control.KeyPress(letter);
            control.Key("Control", false);
            e.Handled = true;
            return;
        }

        var key = e.Key switch
        {
            Key.Enter => "Enter",
            Key.Back => "Backspace",
            Key.Delete => "Delete",
            Key.Tab => "Tab",
            Key.Escape => "GoBack",
            Key.Left => "ArrowLeft",
            Key.Right => "ArrowRight",
            Key.Up => "ArrowUp",
            Key.Down => "ArrowDown",
            Key.Home => "Home",
            Key.End => "End",
            Key.PageUp => "PageUp",
            Key.PageDown => "PageDown",
            _ => null,
        };
        if (key is null) return;
        var shift = e.KeyModifiers.HasFlag(KeyModifiers.Shift);
        if (shift) control.Key("Shift", true);
        control.KeyPress(key);
        if (shift) control.Key("Shift", false);
        e.Handled = true;
    }

    private void OnKeyUp(object? sender, KeyEventArgs e)
    {
        if (_mapping is { } mapping && mapping.KeyUp(e.Key.ToString())) e.Handled = true;
    }

    private void OnTextInput(object? sender, TextInputEventArgs e)
    {
        if (Running is not { Control: { } control } || string.IsNullOrEmpty(e.Text)) return;
        var text = new string(e.Text.Where(c => !char.IsControl(c)).ToArray());
        if (text.Length == 0) return;
        e.Handled = true;
        if (text.All(c => c < 128)) control.Text(text);
        else _ = TypeThroughClipboardAsync(control, text);
    }

    /// <summary>The virtual keyboard only knows plain ASCII; other characters are pasted.</summary>
    private async Task TypeThroughClipboardAsync(EmulatorControl control, string text)
    {
        await Ui.GuardAsync(this, async () =>
        {
            _lastClipboard = text;
            await control.SetClipboardAsync(text);
            SendPaste(control);
        });
    }

    private async Task PasteAsync(EmulatorControl control)
    {
        await Ui.GuardAsync(this, async () =>
        {
            if (AppServices.Settings.ShareClipboard && TopLevel.GetTopLevel(this)?.Clipboard is { } clipboard
                && await clipboard.TryGetTextAsync() is { Length: > 0 } text)
            {
                _lastClipboard = text;
                await control.SetClipboardAsync(text);
            }

            SendPaste(control);
        });
    }

    private static void SendPaste(EmulatorControl control)
    {
        control.Key("Control", true);
        control.KeyPress("v");
        control.Key("Control", false);
    }

    // ---- key mapping ----

    public bool MappingOn => _mapping is not null;

    public void ToggleMapping()
    {
        if (_mapping is not null)
        {
            SetMapping(null);
            return;
        }

        if (Running is not { } session) return;
        var profile = KeyMapProfile.Load(KeyMapFile(session.Instance));
        SetMapping(new KeyMapEngine(profile,
            point => Send(session, point),
            () => (Math.Max(1, _screen.PictureSize.Width), Math.Max(1, _screen.PictureSize.Height))));
        _screen.Focus();
    }

    /// <summary>Picks up edits made in the key mapping page.</summary>
    public void ReloadMapping()
    {
        if (_mapping is null) return;
        SetMapping(null);
        ToggleMapping();
    }

    private void SetMapping(KeyMapEngine? mapping)
    {
        if (_mapping is null && mapping is null) return;
        ReleaseInput();
        _mapping = mapping;
        _badge.IsVisible = mapping is not null;
        if (mapping is not null)
        {
            var look = mapping.Profile.MouseLook;
            _badgeText.Text = "Keyboard mapping on · F12 to turn off" + (look.Enabled ? $" · {look.ToggleKey} captures the mouse" : "");
        }

        Owner?.MappingChanged(mapping is not null);
    }

    private void StartMouseLook()
    {
        if (_mapping is null) return;
        var area = _screen.PictureArea();
        if (area.Width <= 0) return;
        _lookCentreOnScreen = _screen.PointToScreen(area.Center);
        _lookCentre = _screen.PointToClient(_lookCentreOnScreen);
        SetCursorPos(_lookCentreOnScreen.X, _lookCentreOnScreen.Y);
        _screen.Cursor = new Cursor(StandardCursorType.None);
        _mapping.StartMouseLook();
    }

    private void StopMouseLook()
    {
        _mapping?.StopMouseLook();
        _screen.Cursor = Cursor.Default;
    }

    /// <summary>Lifts every finger so nothing stays pressed when attention moves elsewhere.</summary>
    private void ReleaseInput()
    {
        foreach (var id in _pointers.Keys.ToList()) LiftPointer(id);
        EndScroll();
        StopMouseLook();
        _mapping?.ReleaseAll();
    }

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetCursorPos(int x, int y);
}
