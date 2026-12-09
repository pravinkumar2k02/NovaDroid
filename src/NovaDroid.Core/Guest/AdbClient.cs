using System.Diagnostics;
using System.Text;
using NovaDroid.Core.Emulation;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Guest;

public sealed record CommandResult(int ExitCode, string Output, string Error)
{
    public bool Succeeded => ExitCode == 0;
    public string Combined => string.IsNullOrWhiteSpace(Error) ? Output : $"{Output}\n{Error}";
}

/// <summary>Talks to one emulator through NovaDroid's private adb server.</summary>
public sealed class AdbClient(PortableLayout layout, int serverPort, string serial)
{
    public string Serial { get; } = serial;
    public int ServerPort { get; } = serverPort;

    public async Task<CommandResult> RunAsync(IReadOnlyList<string> arguments, TimeSpan? timeout = null, CancellationToken ct = default)
    {
        var start = new ProcessStartInfo(layout.AdbExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        PortableEnvironment.Apply(start, layout, ServerPort);
        start.ArgumentList.Add("-P");
        start.ArgumentList.Add(ServerPort.ToString());
        start.ArgumentList.Add("-s");
        start.ArgumentList.Add(Serial);
        foreach (var argument in arguments) start.ArgumentList.Add(argument);

        using var process = Process.Start(start) ?? throw new NovaDroidException("adb could not be started.");
        var output = process.StandardOutput.ReadToEndAsync(CancellationToken.None);
        var error = process.StandardError.ReadToEndAsync(CancellationToken.None);

        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cancellation.CancelAfter(timeout ?? TimeSpan.FromSeconds(30));
        try
        {
            await process.WaitForExitAsync(cancellation.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            try { process.Kill(entireProcessTree: true); }
            catch (InvalidOperationException) { }
            ct.ThrowIfCancellationRequested();
            return new CommandResult(-1, "", "Android did not answer in time.");
        }

        return new CommandResult(process.ExitCode, await output.ConfigureAwait(false), await error.ConfigureAwait(false));
    }

    /// <summary>Runs a command line in the Android shell. Quote untrusted values with <see cref="Quote"/>.</summary>
    public Task<CommandResult> ShellAsync(string command, TimeSpan? timeout = null, CancellationToken ct = default) =>
        RunAsync(["shell", command], timeout, ct);

    public async Task<string> GetPropAsync(string name, CancellationToken ct = default)
    {
        var result = await ShellAsync($"getprop {Quote(name)}", TimeSpan.FromSeconds(10), ct).ConfigureAwait(false);
        return result.Succeeded ? result.Output.Trim() : "";
    }

    /// <summary>Single-quotes a value for the Android shell so it can never be read as a command.</summary>
    public static string Quote(string value) => "'" + value.Replace("'", "'\\''") + "'";
}
