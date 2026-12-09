using NovaDroid.Core.Control;

namespace NovaDroid.Core.Input;

/// <summary>
/// Turns mouse wheel movement into a finger drag. The engine's own wheel event does not reach apps,
/// so the finger goes down on the first notch, moves with each further one and is lifted by
/// <see cref="End"/> once the wheel rests.
/// </summary>
public sealed class ScrollGesture(int finger, Action<TouchPoint> send)
{
    /// <summary>Share of the screen's height or width that one wheel notch drags.</summary>
    private const double NotchShare = 0.08;

    private bool _down;
    private double _x, _y;

    public bool Active => _down;

    /// <param name="x">Where the pointer is, in picture pixels.</param>
    /// <param name="y">Where the pointer is, in picture pixels.</param>
    /// <param name="notchesX">Wheel movement sideways; positive moves the content right.</param>
    /// <param name="notchesY">Wheel movement; positive is away from the user, which moves the content down.</param>
    /// <param name="width">Picture width in pixels.</param>
    /// <param name="height">Picture height in pixels.</param>
    public void Scroll(int x, int y, double notchesX, double notchesY, int width, int height)
    {
        if (width <= 0 || height <= 0) return;
        var dx = notchesX * width * NotchShare;
        var dy = notchesY * height * NotchShare;
        if (dx == 0 && dy == 0) return;

        // Start again from the pointer when the drag would leave the screen.
        if (_down && (_x + dx < 0 || _x + dx > width - 1 || _y + dy < 0 || _y + dy > height - 1)) End();
        if (!_down)
        {
            _down = true;
            (_x, _y) = (Math.Clamp(x, 0, width - 1), Math.Clamp(y, 0, height - 1));
            Emit(true);
        }

        const int steps = 4;
        var (fromX, fromY) = (_x, _y);
        for (var step = 1; step <= steps; step++)
        {
            _x = Math.Clamp(fromX + dx * step / steps, 0, width - 1);
            _y = Math.Clamp(fromY + dy * step / steps, 0, height - 1);
            Emit(true);
        }
    }

    public void End()
    {
        if (!_down) return;
        _down = false;
        Emit(false);
    }

    private void Emit(bool down) => send(new TouchPoint(finger, (int)Math.Round(_x), (int)Math.Round(_y), down));
}
