using NovaDroid.Core.Control;

namespace NovaDroid.Core.Input;

/// <summary>
/// Geometry between the window, the picture Android is showing and the panel coordinates the engine's
/// touch input expects. The picture turns with the device; the panel never does.
/// </summary>
public static class ScreenMapper
{
    /// <summary>Where a picture sits inside a view when scaled to fit without distortion.</summary>
    public static (double X, double Y, double Width, double Height) Fit(double viewWidth, double viewHeight, int pictureWidth, int pictureHeight)
    {
        if (viewWidth <= 0 || viewHeight <= 0 || pictureWidth <= 0 || pictureHeight <= 0) return (0, 0, 0, 0);
        var scale = Math.Min(viewWidth / pictureWidth, viewHeight / pictureHeight);
        var width = pictureWidth * scale;
        var height = pictureHeight * scale;
        return ((viewWidth - width) / 2, (viewHeight - height) / 2, width, height);
    }

    /// <summary>
    /// A point in the view as a picture pixel. <paramref name="inside"/> is false in the black bars;
    /// the returned pixel is then the nearest one, so a drag can leave the picture and come back.
    /// </summary>
    public static (int X, int Y) ToPicture(double x, double y, double viewWidth, double viewHeight,
        int pictureWidth, int pictureHeight, out bool inside)
    {
        var area = Fit(viewWidth, viewHeight, pictureWidth, pictureHeight);
        if (area.Width <= 0)
        {
            inside = false;
            return (0, 0);
        }

        var fx = (x - area.X) / area.Width;
        var fy = (y - area.Y) / area.Height;
        inside = fx is >= 0 and <= 1 && fy is >= 0 and <= 1;
        return (Math.Clamp((int)(fx * pictureWidth), 0, pictureWidth - 1),
                Math.Clamp((int)(fy * pictureHeight), 0, pictureHeight - 1));
    }

    /// <summary>A picture pixel as a panel pixel, for a device turned by <paramref name="rotation"/> quarter turns.</summary>
    public static (int X, int Y) ToPanel(int x, int y, int rotation, int panelWidth, int panelHeight)
    {
        var (px, py) = (rotation & 3) switch
        {
            1 => (panelWidth - 1 - y, x),
            2 => (panelWidth - 1 - x, panelHeight - 1 - y),
            3 => (y, panelHeight - 1 - x),
            _ => (x, y),
        };
        return (Math.Clamp(px, 0, panelWidth - 1), Math.Clamp(py, 0, panelHeight - 1));
    }

    public static TouchPoint ToPanel(TouchPoint point, int rotation, int panelWidth, int panelHeight)
    {
        var (x, y) = ToPanel(point.X, point.Y, rotation, panelWidth, panelHeight);
        return point with { X = x, Y = y };
    }
}
