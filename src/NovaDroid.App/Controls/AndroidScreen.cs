using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using Avalonia.Threading;
using NovaDroid.Core.Control;
using NovaDroid.Core.Input;

namespace NovaDroid.App.Controls;

/// <summary>Draws the Android picture, scaled to fit with black bars.</summary>
public sealed class AndroidScreen : Control
{
    private readonly object _gate = new();
    private byte[] _staging = [];
    private int _stagingWidth, _stagingHeight, _stagingRotation;
    private bool _updatePending;
    private WriteableBitmap? _bitmap;

    public AndroidScreen()
    {
        Focusable = true;
        ClipToBounds = true;
        RenderOptions.SetBitmapInterpolationMode(this, BitmapInterpolationMode.MediumQuality);
    }

    /// <summary>Size of the picture on screen, which swaps when the device is turned.</summary>
    public PixelSize PictureSize { get; private set; }

    public int PictureRotation { get; private set; }

    public bool HasPicture => _bitmap is not null;

    /// <summary>Called on the stream's thread. The pixels are only valid until this returns.</summary>
    public unsafe void Push(FrameInfo frame)
    {
        var length = frame.Width * frame.Height * 4;
        bool schedule;
        lock (_gate)
        {
            if (_staging.Length < length) _staging = new byte[length];
            fixed (byte* target = _staging)
                Buffer.MemoryCopy((void*)frame.Pixels, target, _staging.Length, length);
            _stagingWidth = frame.Width;
            _stagingHeight = frame.Height;
            _stagingRotation = frame.Rotation;
            // Frames arriving faster than the UI draws replace each other instead of queueing.
            schedule = !_updatePending;
            _updatePending = true;
        }

        if (schedule) Dispatcher.UIThread.Post(Present, DispatcherPriority.Render);
    }

    private unsafe void Present()
    {
        lock (_gate)
        {
            if (!_updatePending) return;
            _updatePending = false;
            var size = new PixelSize(_stagingWidth, _stagingHeight);
            if (_bitmap is null || _bitmap.PixelSize != size)
            {
                _bitmap?.Dispose();
                _bitmap = new WriteableBitmap(size, new Vector(96, 96), PixelFormat.Rgba8888, AlphaFormat.Opaque);
            }

            using (var buffer = _bitmap.Lock())
            {
                var row = size.Width * 4;
                fixed (byte* source = _staging)
                {
                    for (var y = 0; y < size.Height; y++)
                        Buffer.MemoryCopy(source + (long)y * row, (byte*)buffer.Address + (long)y * buffer.RowBytes, buffer.RowBytes, row);
                }
            }

            PictureSize = size;
            PictureRotation = _stagingRotation;
        }

        InvalidateVisual();
    }

    public void Clear()
    {
        lock (_gate) _updatePending = false;
        _bitmap?.Dispose();
        _bitmap = null;
        PictureSize = default;
        PictureRotation = 0;
        InvalidateVisual();
    }

    /// <summary>Maps a pointer position to a picture pixel; false when there is no picture or it hit a black bar.</summary>
    public bool TryMap(Point point, out int x, out int y)
    {
        (x, y) = ScreenMapper.ToPicture(point.X, point.Y, Bounds.Width, Bounds.Height, PictureSize.Width, PictureSize.Height, out var inside);
        return inside;
    }

    public Rect PictureArea()
    {
        var area = ScreenMapper.Fit(Bounds.Width, Bounds.Height, PictureSize.Width, PictureSize.Height);
        return new Rect(area.X, area.Y, area.Width, area.Height);
    }

    public override void Render(DrawingContext context)
    {
        context.FillRectangle(Brushes.Black, new Rect(Bounds.Size));
        if (_bitmap is not null)
            context.DrawImage(_bitmap, new Rect(0, 0, PictureSize.Width, PictureSize.Height), PictureArea());
    }
}
