using NovaDroid.Core.Config;
using NovaDroid.Core.Control;

namespace NovaDroid.Core.Input;

public enum BindingKind
{
    /// <summary>A finger rests on the spot for as long as the key is held.</summary>
    Tap,
    /// <summary>Four keys drag a virtual stick around a centre point.</summary>
    Joystick,
    /// <summary>One press flicks from the spot by an offset.</summary>
    Swipe,
}

public sealed class KeyBinding
{
    public BindingKind Kind { get; set; }
    public string Key { get; set; } = "";
    public string Up { get; set; } = "W";
    public string Down { get; set; } = "S";
    public string Left { get; set; } = "A";
    public string Right { get; set; } = "D";

    // Positions are fractions of the screen (0..1) so a map works at any resolution.
    public double X { get; set; }
    public double Y { get; set; }
    public double Radius { get; set; } = 0.12;
    public double SwipeX { get; set; }
    public double SwipeY { get; set; } = -0.2;

    public string Describe() => Kind switch
    {
        BindingKind.Joystick => $"{Up}{Left}{Down}{Right}",
        BindingKind.Swipe => $"{Key} ⇢",
        _ => Key,
    };

    public bool Uses(string key) => Kind == BindingKind.Joystick
        ? key == Up || key == Down || key == Left || key == Right
        : key == Key;
}

public sealed class MouseLookSettings
{
    public bool Enabled { get; set; }
    /// <summary>Key that captures and releases the mouse.</summary>
    public string ToggleKey { get; set; } = "Tab";
    public double X { get; set; } = 0.7;
    public double Y { get; set; } = 0.5;
    public double Sensitivity { get; set; } = 1.0;
}

public sealed class KeyMapProfile
{
    public string Name { get; set; } = "Default";
    public List<KeyBinding> Bindings { get; set; } = [];
    public MouseLookSettings MouseLook { get; set; } = new();

    public static KeyMapProfile GamePreset() => new()
    {
        Name = "Default",
        Bindings =
        [
            new KeyBinding { Kind = BindingKind.Joystick, X = 0.18, Y = 0.72, Radius = 0.12 },
            new KeyBinding { Kind = BindingKind.Tap, Key = "Space", X = 0.85, Y = 0.75 },
        ],
    };

    public static KeyMapProfile Load(string file) => ConfigStore.Load<KeyMapProfile>(file) ?? GamePreset();
    public void Save(string file) => ConfigStore.Save(file, this);
}

/// <summary>
/// Turns key presses and mouse movement into touches. It only runs while the user has switched
/// mapping on, so ordinary typing and Windows shortcuts are never affected.
/// </summary>
public sealed class KeyMapEngine(KeyMapProfile profile, Action<TouchPoint> send, Func<(int Width, int Height)> screen)
{
    private const int MaxFingers = 9;
    private const int LookFinger = 9;
    private readonly HashSet<string> _held = [];
    private readonly Dictionary<int, (int X, int Y)> _down = [];
    private double _lookX, _lookY;

    public KeyMapProfile Profile => profile;
    public bool MouseLookActive { get; private set; }

    public bool IsMapped(string key) => profile.Bindings.Take(MaxFingers).Any(b => b.Uses(key));

    private (int X, int Y) Pixel(double x, double y)
    {
        var (width, height) = screen();
        return (Math.Clamp((int)Math.Round(x * width), 0, width - 1), Math.Clamp((int)Math.Round(y * height), 0, height - 1));
    }

    private void Finger(int id, (int X, int Y) point, bool down)
    {
        if (down) _down[id] = point;
        else _down.Remove(id);
        send(new TouchPoint(id, point.X, point.Y, down));
    }

    public bool KeyDown(string key)
    {
        var handled = false;
        var repeat = !_held.Add(key);
        for (var i = 0; i < Math.Min(profile.Bindings.Count, MaxFingers); i++)
        {
            var binding = profile.Bindings[i];
            if (!binding.Uses(key)) continue;
            handled = true;
            if (repeat) continue;
            switch (binding.Kind)
            {
                case BindingKind.Tap:
                    Finger(i, Pixel(binding.X, binding.Y), true);
                    break;
                case BindingKind.Joystick:
                    MoveStick(i, binding);
                    break;
                case BindingKind.Swipe:
                    var from = Pixel(binding.X, binding.Y);
                    Finger(i, from, true);
                    for (var step = 1; step <= 6; step++)
                        Finger(i, Pixel(binding.X + binding.SwipeX * step / 6, binding.Y + binding.SwipeY * step / 6), true);
                    Finger(i, Pixel(binding.X + binding.SwipeX, binding.Y + binding.SwipeY), false);
                    break;
            }
        }

        return handled;
    }

    public bool KeyUp(string key)
    {
        _held.Remove(key);
        var handled = false;
        for (var i = 0; i < Math.Min(profile.Bindings.Count, MaxFingers); i++)
        {
            var binding = profile.Bindings[i];
            if (!binding.Uses(key)) continue;
            handled = true;
            if (binding.Kind == BindingKind.Joystick) MoveStick(i, binding);
            else if (binding.Kind == BindingKind.Tap && _down.TryGetValue(i, out var point)) Finger(i, point, false);
        }

        return handled;
    }

    private void MoveStick(int finger, KeyBinding binding)
    {
        double dx = (_held.Contains(binding.Right) ? 1 : 0) - (_held.Contains(binding.Left) ? 1 : 0);
        double dy = (_held.Contains(binding.Down) ? 1 : 0) - (_held.Contains(binding.Up) ? 1 : 0);
        if (dx == 0 && dy == 0)
        {
            if (_down.TryGetValue(finger, out var last)) Finger(finger, last, false);
            return;
        }

        var (width, height) = screen();
        var radius = binding.Radius * Math.Min(width, height);
        var length = Math.Sqrt(dx * dx + dy * dy);
        var centre = Pixel(binding.X, binding.Y);
        if (!_down.ContainsKey(finger)) Finger(finger, centre, true);
        Finger(finger, (
            Math.Clamp(centre.X + (int)Math.Round(dx / length * radius), 0, width - 1),
            Math.Clamp(centre.Y + (int)Math.Round(dy / length * radius), 0, height - 1)), true);
    }

    public void StartMouseLook()
    {
        if (!profile.MouseLook.Enabled || MouseLookActive) return;
        MouseLookActive = true;
        (_lookX, _lookY) = (profile.MouseLook.X, profile.MouseLook.Y);
        Finger(LookFinger, Pixel(_lookX, _lookY), true);
    }

    /// <summary>Moves the look finger by a mouse delta given as fractions of the screen.</summary>
    public void MouseMove(double dx, double dy)
    {
        if (!MouseLookActive) return;
        var settings = profile.MouseLook;
        _lookX += dx * settings.Sensitivity;
        _lookY += dy * settings.Sensitivity;
        if (Math.Abs(_lookX - settings.X) > 0.2 || Math.Abs(_lookY - settings.Y) > 0.2)
        {
            // Lift and put the finger back in the middle so the view can keep turning.
            Finger(LookFinger, Pixel(_lookX, _lookY), false);
            (_lookX, _lookY) = (settings.X, settings.Y);
        }

        Finger(LookFinger, Pixel(_lookX, _lookY), true);
    }

    public void StopMouseLook()
    {
        if (!MouseLookActive) return;
        MouseLookActive = false;
        if (_down.TryGetValue(LookFinger, out var point)) Finger(LookFinger, point, false);
    }

    /// <summary>Lifts every finger, for example when the window loses focus.</summary>
    public void ReleaseAll()
    {
        StopMouseLook();
        _held.Clear();
        foreach (var (id, point) in _down.ToList()) Finger(id, point, false);
    }
}
