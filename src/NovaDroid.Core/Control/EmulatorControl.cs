using System.Threading.Channels;
using Android.Emulation.Control;
using Google.Protobuf.WellKnownTypes;
using Grpc.Core;
using Grpc.Net.Client;
using NovaDroid.Core.Logging;

namespace NovaDroid.Core.Control;

public readonly record struct TouchPoint(int Id, int X, int Y, bool Down);

/// <summary>
/// Client for the engine's local gRPC control interface. The connection is bound to loopback and
/// authenticated with the per-launch token the engine generates.
/// </summary>
public sealed class EmulatorControl : IDisposable
{
    private readonly GrpcChannel _channel;
    private readonly EmulatorController.EmulatorControllerClient _client;
    private readonly Metadata _headers;
    private readonly Channel<InputEvent> _input = Channel.CreateBounded<InputEvent>(
        new BoundedChannelOptions(512) { FullMode = BoundedChannelFullMode.DropOldest, SingleReader = true });
    private readonly CancellationTokenSource _lifetime = new();

    public EmulatorControl(int port, string token)
    {
        _channel = GrpcChannel.ForAddress($"http://127.0.0.1:{port}", new GrpcChannelOptions
        {
            // Uncompressed screenshots can be large.
            MaxReceiveMessageSize = 64 * 1024 * 1024,
        });
        _client = new EmulatorController.EmulatorControllerClient(_channel);
        _headers = new Metadata();
        if (!string.IsNullOrEmpty(token)) _headers.Add("authorization", $"Bearer {token}");
        _ = Task.Run(PumpInputAsync);
    }

    internal EmulatorController.EmulatorControllerClient Client => _client;
    internal Metadata Headers => _headers;

    private CallOptions Options(CancellationToken ct, double seconds = 10) =>
        new(_headers, DateTime.UtcNow.AddSeconds(seconds), ct);

    public async Task<bool> IsBootedAsync(CancellationToken ct = default)
    {
        var status = await _client.getStatusAsync(new Empty(), Options(ct, 5));
        return status.Booted;
    }

    // ---- Input: one ordered stream, so touches arrive in the order they happened ----

    public void Touch(params TouchPoint[] points)
    {
        var message = new TouchEvent();
        foreach (var point in points)
            message.Touches.Add(new Android.Emulation.Control.Touch
            {
                X = point.X,
                Y = point.Y,
                Identifier = point.Id,
                Pressure = point.Down ? 1024 : 0,
                TouchMajor = point.Down ? 12 : 0,
                TouchMinor = point.Down ? 12 : 0,
            });
        _input.Writer.TryWrite(new InputEvent { TouchEvent = message });
    }

    /// <summary>Sends a W3C UI key value such as "Enter", "ArrowUp", "GoBack" or "a".</summary>
    public void Key(string key, bool down) => _input.Writer.TryWrite(new InputEvent
    {
        KeyEvent = new KeyboardEvent
        {
            Key = key,
            EventType = down ? KeyboardEvent.Types.KeyEventType.Keydown : KeyboardEvent.Types.KeyEventType.Keyup,
        },
    });

    public void KeyPress(string key) => _input.Writer.TryWrite(new InputEvent
    {
        KeyEvent = new KeyboardEvent { Key = key, EventType = KeyboardEvent.Types.KeyEventType.Keypress },
    });

    public void Text(string text) => _input.Writer.TryWrite(new InputEvent
    {
        KeyEvent = new KeyboardEvent { Text = text, EventType = KeyboardEvent.Types.KeyEventType.Keypress },
    });

    private async Task PumpInputAsync()
    {
        while (!_lifetime.IsCancellationRequested)
        {
            try
            {
                using var call = _client.streamInputEvent(new CallOptions(_headers, cancellationToken: _lifetime.Token));
                await foreach (var item in _input.Reader.ReadAllAsync(_lifetime.Token))
                    await call.RequestStream.WriteAsync(item, _lifetime.Token);
                await call.RequestStream.CompleteAsync();
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch (Exception ex) when (ex is RpcException or InvalidOperationException or IOException)
            {
                if (_lifetime.IsCancellationRequested) return;
                Log.Warn("input", $"Input stream was interrupted: {ex.Message}");
                try { await Task.Delay(500, _lifetime.Token); }
                catch (OperationCanceledException) { return; }
            }
        }
    }

    // ---- Clipboard, rotation, screenshots ----

    public async Task SetClipboardAsync(string text, CancellationToken ct = default) =>
        await _client.setClipboardAsync(new ClipData { Text = text }, Options(ct));

    public async Task<string> GetClipboardAsync(CancellationToken ct = default) =>
        (await _client.getClipboardAsync(new Empty(), Options(ct))).Text;

    public async IAsyncEnumerable<string> ClipboardChangesAsync([System.Runtime.CompilerServices.EnumeratorCancellation] CancellationToken ct)
    {
        using var call = _client.streamClipboard(new Empty(), new CallOptions(_headers, cancellationToken: ct));
        while (await call.ResponseStream.MoveNext(ct))
            yield return call.ResponseStream.Current.Text;
    }

    /// <summary>Turns the virtual device to a quarter-turn position: 0 is portrait, 1 landscape.</summary>
    public async Task SetRotationAsync(int quarterTurns, CancellationToken ct = default)
    {
        var degrees = (quarterTurns % 4) switch { 1 => 90f, 2 => 180f, 3 => -90f, _ => 0f };
        var request = new PhysicalModelValue
        {
            Target = PhysicalModelValue.Types.PhysicalType.Rotation,
            Value = new ParameterValue(),
        };
        request.Value.Data.Add(0f);
        request.Value.Data.Add(0f);
        request.Value.Data.Add(degrees);
        await _client.setPhysicalModelAsync(request, Options(ct));
    }

    public async Task<byte[]> ScreenshotPngAsync(CancellationToken ct = default)
    {
        var image = await _client.getScreenshotAsync(new ImageFormat { Format = ImageFormat.Types.ImgFormat.Png }, Options(ct, 30));
        return image.Image_.ToByteArray();
    }

    public void Dispose()
    {
        _lifetime.Cancel();
        _input.Writer.TryComplete();
        _channel.Dispose();
    }
}
