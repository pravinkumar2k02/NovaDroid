using System.Diagnostics;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Emulation;

/// <summary>NovaDroid's own adb server, on a private port and owned by this process.</summary>
public sealed class AdbServer(PortableLayout layout) : IDisposable
{
    private readonly ProcessJob _job = new();
    private Process? _process;
    private readonly SemaphoreSlim _gate = new(1, 1);

    public int Port { get; private set; }

    public async Task EnsureStartedAsync(CancellationToken ct)
    {
        await _gate.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (_process is { HasExited: false }) return;
            if (!File.Exists(layout.AdbExe))
                throw new NovaDroidException("adb.exe is missing.", "Run the setup step again to download the platform tools.");

            Port = PortableEnvironment.FindFreePort(15037);
            var start = new ProcessStartInfo(layout.AdbExe)
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
            };
            PortableEnvironment.Apply(start, layout, Port);
            foreach (var argument in new[] { "-P", Port.ToString(), "nodaemon", "server" })
                start.ArgumentList.Add(argument);

            _process = Process.Start(start) ?? throw new NovaDroidException("The adb server could not be started.");
            _job.Add(_process);
            _process.OutputDataReceived += (_, _) => { };
            _process.ErrorDataReceived += (_, _) => { };
            _process.BeginOutputReadLine();
            _process.BeginErrorReadLine();

            for (var attempt = 0; attempt < 50; attempt++)
            {
                if (PortableEnvironment.PortsInUse().Contains(Port))
                {
                    Log.Info("adb", $"Private adb server listening on port {Port}");
                    return;
                }

                if (_process.HasExited) break;
                await Task.Delay(200, ct).ConfigureAwait(false);
            }

            throw new NovaDroidException("The adb server did not start.", "A security product may be blocking adb.exe. See logs for details.");
        }
        finally
        {
            _gate.Release();
        }
    }

    public void Dispose() => _job.Dispose();
}
