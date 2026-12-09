using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using NovaDroid.App.Controls;
using NovaDroid.Core.Config;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Input;
using NovaDroid.Core.Logging;
using KeyBinding = NovaDroid.Core.Input.KeyBinding;

namespace NovaDroid.App.Views;

/// <summary>Visual editor: drag markers onto a picture of the Android screen and give them keys.</summary>
public sealed class KeyMappingPage : UserControl, IPage
{
    private readonly DevicePage _device;
    private readonly Canvas _canvas = new() { ClipToBounds = true };
    private readonly Image _background = new() { Stretch = Stretch.Fill };
    private readonly StackPanel _editor = Ui.Column(8);
    private readonly TextBlock _hint = Ui.Muted("");
    private readonly CheckBox _look = new() { Content = "Mouse look: the mouse turns the view" };
    private readonly NumericUpDown _sensitivity = new() { Minimum = 0.2M, Maximum = 5, Increment = 0.1M, FormatString = "0.0", Width = 130 };
    private KeyMapProfile _profile = KeyMapProfile.GamePreset();
    private InstanceConfig? _instance;
    private KeyBinding? _selected;
    private Action<string>? _capture;
    private bool _loading;
    private bool _lookSelected;

    public KeyMappingPage(DevicePage device)
    {
        _device = device;
        _look.IsCheckedChanged += (_, _) =>
        {
            if (_loading) return;
            _profile.MouseLook.Enabled = _look.IsChecked == true;
            Changed();
        };
        _sensitivity.ValueChanged += (_, e) =>
        {
            if (_loading || e.NewValue is not { } value) return;
            _profile.MouseLook.Sensitivity = (double)value;
            Changed();
        };
        AddHandler(KeyDownEvent, OnCaptureKey, RoutingStrategies.Tunnel);

        var add = Ui.Wrap(
            Ui.Button("Add tap key", () => Add(new KeyBinding { Kind = BindingKind.Tap, Key = "E", X = 0.5, Y = 0.5 })),
            Ui.Button("Add joystick (WASD)", () => Add(new KeyBinding { Kind = BindingKind.Joystick, X = 0.2, Y = 0.7 })),
            Ui.Button("Add swipe", () => Add(new KeyBinding { Kind = BindingKind.Swipe, Key = "Q", X = 0.5, Y = 0.6 })),
            Ui.Button("Game preset", () => { _profile = KeyMapProfile.GamePreset(); _selected = null; Changed(); Load(); }),
            Ui.Button("Clear all", () => { _profile.Bindings.Clear(); _profile.MouseLook.Enabled = false; _selected = null; Changed(); Load(); }),
            Ui.Button("Refresh picture", () => _ = RefreshPictureAsync()));

        var frame = new Border
        {
            Background = new SolidColorBrush(Color.Parse("#05060A")),
            CornerRadius = new CornerRadius(8),
            HorizontalAlignment = HorizontalAlignment.Left,
            ClipToBounds = true,
            Child = _canvas,
        };

        Content = Ui.Page("Keyboard mapping",
            "Keys only turn into touches while mapping is switched on with F12 on the Home page. Ordinary typing is never affected.",
            add,
            Ui.Wrap(_look, Ui.Row(8, new TextBlock { Text = "Sensitivity", VerticalAlignment = VerticalAlignment.Center }, _sensitivity)),
            _hint, frame, Ui.Card(_editor));
        Focusable = true;
    }

    public void Activated()
    {
        var instance = AppServices.Selected;
        if (instance?.Id != _instance?.Id)
        {
            _instance = instance;
            _selected = null;
            _profile = instance is null ? KeyMapProfile.GamePreset() : KeyMapProfile.Load(DevicePage.KeyMapFile(instance));
        }

        Load();
        _ = RefreshPictureAsync();
    }

    private void Load()
    {
        _loading = true;
        _look.IsChecked = _profile.MouseLook.Enabled;
        _sensitivity.Value = (decimal)_profile.MouseLook.Sensitivity;
        _loading = false;
        Layout_();
        BuildEditor();
    }

    private void Changed()
    {
        if (_instance is not null)
        {
            try
            {
                _profile.Save(DevicePage.KeyMapFile(_instance));
                _device.ReloadMapping();
                _hint.Text = "Saved. Drag a marker to move it.";
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                Log.Warn("keymap", "The key map could not be saved", ex);
                _hint.Text = "Could not save: " + ex.Message;
            }
        }

        Layout_();
        BuildEditor();
    }

    private void Add(KeyBinding binding)
    {
        if (_profile.Bindings.Count >= 9)
        {
            _hint.Text = "Nine bindings is the most Android can hold down at once.";
            return;
        }

        _profile.Bindings.Add(binding);
        _selected = binding;
        _lookSelected = false;
        Changed();
    }

    private async Task RefreshPictureAsync()
    {
        if (AppServices.Current is not { State: EmulatorState.Running, Control: { } control })
        {
            _background.Source = null;
            _hint.Text = "Start Android and press 'Refresh picture' to place keys over your game.";
            Layout_();
            return;
        }

        try
        {
            var png = await control.ScreenshotPngAsync();
            using var stream = new MemoryStream(png);
            _background.Source = new Bitmap(stream);
            Layout_();
        }
        catch (Exception ex)
        {
            Log.Warn("keymap", "No screenshot for the editor", ex);
        }
    }

    private Size EditorSize()
    {
        double aspect;
        if (_background.Source is { } picture && picture.Size.Height > 0) aspect = picture.Size.Width / picture.Size.Height;
        else
        {
            var hardware = _instance is null ? null : Core.Hardware.PerformancePlanner.Plan(_instance, AppServices.Host);
            aspect = hardware is null ? 9.0 / 16 : (double)hardware.Width / hardware.Height;
        }

        var height = 520.0;
        var width = height * aspect;
        if (width > 780)
        {
            width = 780;
            height = width / aspect;
        }

        return new Size(width, height);
    }

    /// <summary>Redraws the picture and the markers on it.</summary>
    private void Layout_()
    {
        var size = EditorSize();
        _canvas.Width = size.Width;
        _canvas.Height = size.Height;
        _canvas.Children.Clear();
        _background.Width = size.Width;
        _background.Height = size.Height;
        _canvas.Children.Add(_background);

        foreach (var binding in _profile.Bindings)
        {
            var diameter = binding.Kind == BindingKind.Joystick
                ? Math.Max(44, binding.Radius * 2 * Math.Min(size.Width, size.Height))
                : 40;
            var current = binding;
            Marker(binding.Describe(), binding.X, binding.Y, diameter, binding == _selected,
                (x, y) => { current.X = x; current.Y = y; },
                () => { _selected = current; _lookSelected = false; });
        }

        if (_profile.MouseLook.Enabled)
            Marker("Look", _profile.MouseLook.X, _profile.MouseLook.Y, 48, _lookSelected,
                (x, y) => { _profile.MouseLook.X = x; _profile.MouseLook.Y = y; },
                () => { _selected = null; _lookSelected = true; });
    }

    private void Marker(string text, double x, double y, double diameter, bool selected, Action<double, double> move, Action select)
    {
        var marker = new Border
        {
            Width = diameter,
            Height = diameter,
            CornerRadius = new CornerRadius(diameter / 2),
            Background = new SolidColorBrush(Color.Parse(selected ? "#D07C5CFF" : "#9014A8D0")),
            BorderBrush = Brushes.White,
            BorderThickness = new Thickness(selected ? 2 : 1),
            Cursor = new Cursor(StandardCursorType.SizeAll),
            Child = new TextBlock
            {
                Text = text,
                Foreground = Brushes.White,
                FontSize = 12,
                FontWeight = FontWeight.Bold,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            },
        };
        Canvas.SetLeft(marker, x * _canvas.Width - diameter / 2);
        Canvas.SetTop(marker, y * _canvas.Height - diameter / 2);

        var dragging = false;
        marker.PointerPressed += (_, e) =>
        {
            dragging = true;
            e.Pointer.Capture(marker);
            select();
            e.Handled = true;
        };
        marker.PointerMoved += (_, e) =>
        {
            if (!dragging) return;
            var point = e.GetPosition(_canvas);
            var nx = Math.Clamp(point.X / _canvas.Width, 0, 1);
            var ny = Math.Clamp(point.Y / _canvas.Height, 0, 1);
            move(nx, ny);
            Canvas.SetLeft(marker, nx * _canvas.Width - diameter / 2);
            Canvas.SetTop(marker, ny * _canvas.Height - diameter / 2);
        };
        marker.PointerReleased += (_, e) =>
        {
            if (!dragging) return;
            dragging = false;
            e.Pointer.Capture(null);
            Changed();
        };
        _canvas.Children.Add(marker);
    }

    private void BuildEditor()
    {
        _capture = null;
        _editor.Children.Clear();

        if (_lookSelected && _profile.MouseLook.Enabled)
        {
            _editor.Children.Add(Ui.Heading("Mouse look"));
            _editor.Children.Add(Ui.Field("Capture / release key", KeyButton(_profile.MouseLook.ToggleKey, key => _profile.MouseLook.ToggleKey = key)));
            _editor.Children.Add(Ui.Muted("While captured, moving the mouse drags a finger from this spot. Press the key again or Esc to release."));
            return;
        }

        if (_selected is not { } binding)
        {
            _editor.Children.Add(Ui.Muted("Select a marker to change its key."));
            return;
        }

        _editor.Children.Add(Ui.Heading(binding.Kind switch
        {
            BindingKind.Joystick => "Joystick",
            BindingKind.Swipe => "Swipe",
            _ => "Tap",
        }));

        if (binding.Kind == BindingKind.Joystick)
        {
            _editor.Children.Add(Ui.Field("Up", KeyButton(binding.Up, key => binding.Up = key)));
            _editor.Children.Add(Ui.Field("Down", KeyButton(binding.Down, key => binding.Down = key)));
            _editor.Children.Add(Ui.Field("Left", KeyButton(binding.Left, key => binding.Left = key)));
            _editor.Children.Add(Ui.Field("Right", KeyButton(binding.Right, key => binding.Right = key)));
            _editor.Children.Add(Ui.Field("Reach", Fraction(binding.Radius, 0.03, 0.4, v => binding.Radius = v), "Share of the screen's shorter side"));
        }
        else
        {
            _editor.Children.Add(Ui.Field("Key", KeyButton(binding.Key, key => binding.Key = key)));
            if (binding.Kind == BindingKind.Swipe)
            {
                _editor.Children.Add(Ui.Field("Move across", Fraction(binding.SwipeX, -1, 1, v => binding.SwipeX = v), "Share of width, negative is left"));
                _editor.Children.Add(Ui.Field("Move down", Fraction(binding.SwipeY, -1, 1, v => binding.SwipeY = v), "Share of height, negative is up"));
            }
        }

        _editor.Children.Add(Ui.Wrap(Ui.Button("Remove", () =>
        {
            _profile.Bindings.Remove(binding);
            _selected = null;
            Changed();
        })));
    }

    private NumericUpDown Fraction(double value, double minimum, double maximum, Action<double> set)
    {
        var box = new NumericUpDown
        {
            Minimum = (decimal)minimum, Maximum = (decimal)maximum, Increment = 0.01M, FormatString = "0.00",
            Value = (decimal)value, Width = 150,
        };
        box.ValueChanged += (_, e) =>
        {
            if (e.NewValue is not { } number) return;
            set((double)number);
            Changed();
        };
        return box;
    }

    private Button KeyButton(string current, Action<string> assign)
    {
        var button = new Button { Content = current, MinWidth = 120 };
        button.Click += (_, _) =>
        {
            button.Content = "Press a key…";
            _capture = key =>
            {
                assign(key);
                Changed();
            };
            Focus();
        };
        return button;
    }

    private void OnCaptureKey(object? sender, KeyEventArgs e)
    {
        if (_capture is not { } capture) return;
        e.Handled = true;
        _capture = null;
        // Escape cancels; F11 and F12 belong to NovaDroid itself.
        if (e.Key is Key.Escape or Key.F11 or Key.F12) BuildEditor();
        else capture(e.Key.ToString());
    }
}
