using System.IO.MemoryMappedFiles;
using Android.Emulation.Control;
using Grpc.Core;
using NovaDroid.Core.Logging;

namespace NovaDroid.Core.Control;

/// <summary>One display frame. Pixels are RGBA, top row first, and only valid during the callback.</summary>
public readonly record struct FrameInfo(IntPtr Pixels, int Width, int Height, int Rotation, long Sequence);

/// <summary>
/// Receives the Android screen. The map file must be inside the engine's TEMP folder. The engine writes pixels straight into a memory-mapped file and
/// sends only a notification over gRPC, which avoids serialising every frame.
/// </summary>
public sealed class FrameStream : IDisposable
{
    private readonly EmulatorControl _control;
    private readonly string _mapFile;
    private readonly CancellationTokenSource _lifetime = new();
    private Task? _task;
    private long _frames;

    public FrameStream(EmulatorControl control, string mapFile)
    {
        _control = control;
        _mapFile = mapFile;
    }

    /// <summary>Frames delivered since the stream started; the screen only produces frames when it changes.</summary>
    public long FramesReceived => Interlocked.Read(ref _frames);

    public string? LastError { get; private set; }

    public void Start(int width, int height, Action<FrameInfo> onFrame) =>
        _task = Task.Run(() => RunAsync(width, height, onFrame, _lifetime.Token));

    private async Task RunAsync(int width, int height, Action<FrameInfo> onFrame, CancellationToken ct)
    {
        // Sized for either orientation.
        var longest = Math.Max(width, height);
        var capacity = (long)width * height * 4;
        capacity = Math.Max(capacity, 4L * longest * Math.Min(width, height));

        Directory.CreateDirectory(Path.GetDirectoryName(_mapFile)!);
        await using var file = new FileStream(_mapFile, FileMode.Create, FileAccess.ReadWrite, FileShare.ReadWrite);
        file.SetLength(capacity);
        using var map = MemoryMappedFile.CreateFromFile(file, null, capacity, MemoryMappedFileAccess.ReadWrite, HandleInheritability.None, leaveOpen: true);
        using var view = map.CreateViewAccessor(0, capacity, MemoryMappedFileAccess.Read);

        var handle = view.SafeMemoryMappedViewHandle;
        var added = false;
        handle.DangerousAddRef(ref added);
        try
        {
            var pixels = handle.DangerousGetHandle() + (nint)view.PointerOffset;
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    var format = new ImageFormat
                    {
                        Format = ImageFormat.Types.ImgFormat.Rgba8888,
                        Transport = new ImageTransport
                        {
                            Channel = ImageTransport.Types.TransportChannel.Mmap,
                            Handle = new Uri(_mapFile).AbsoluteUri,
                        },
                    };
                    using var call = _control.Client.streamScreenshot(format, new CallOptions(_control.Headers, cancellationToken: ct));
                    while (await call.ResponseStream.MoveNext(ct).ConfigureAwait(false))
                    {
                        var image = call.ResponseStream.Current;
                        var w = (int)image.Format.Width;
                        var h = (int)image.Format.Height;
                        if (w <= 0 || h <= 0 || (long)w * h * 4 > capacity) continue;
                        LastError = null;
                        Interlocked.Increment(ref _frames);
                        onFrame(new FrameInfo(pixels, w, h, (int)(image.Format.Rotation?.Rotation_ ?? 0), image.Seq));
                    }
                }
                catch (RpcException ex) when (!ct.IsCancellationRequested)
                {
                    LastError = ex.Status.Detail;
                    Log.Warn("display", $"Screen stream interrupted: {ex.Status.StatusCode} {ex.Status.Detail}");
                }

                if (!ct.IsCancellationRequested) await Task.Delay(1000, ct).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException) { }
        catch (RpcException) when (ct.IsCancellationRequested) { }
        catch (Exception ex)
        {
            LastError = ex.Message;
            Log.Error("display", "Screen stream stopped", ex);
        }
        finally
        {
            if (added) handle.DangerousRelease();
        }
    }

    public void Dispose()
    {
        _lifetime.Cancel();
        try { _task?.Wait(TimeSpan.FromSeconds(3)); }
        catch (AggregateException) { }
        try { File.Delete(_mapFile); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }
}
