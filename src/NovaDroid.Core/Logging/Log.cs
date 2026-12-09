using System.Text.Json;

namespace NovaDroid.Core.Logging;

public enum LogLevel { Debug, Info, Warn, Error }

public sealed record LogEntry(DateTimeOffset Time, LogLevel Level, string Category, string Message, string? Exception);

/// <summary>
/// Local structured logging: one JSON object per line, one file per day. Nothing leaves the machine.
/// </summary>
public static partial class Log
{
    private const int KeepDays = 14;
    private static readonly Lock Gate = new();
    private static string? _directory;
    private static readonly Queue<LogEntry> Recent = new();

    public static event Action<LogEntry>? Written;

    public static void Initialize(string directory)
    {
        lock (Gate)
        {
            Directory.CreateDirectory(directory);
            _directory = directory;
            foreach (var file in Directory.EnumerateFiles(directory, "novadroid-*.log"))
            {
                try
                {
                    if (File.GetLastWriteTime(file) < DateTime.Now.AddDays(-KeepDays))
                        File.Delete(file);
                }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }
    }

    public static string? CurrentFile =>
        _directory is null ? null : Path.Combine(_directory, $"novadroid-{DateTime.Now:yyyyMMdd}.log");

    public static IReadOnlyList<LogEntry> Snapshot()
    {
        lock (Gate) return Recent.ToArray();
    }

    public static void Debug(string category, string message) => Write(LogLevel.Debug, category, message, null);
    public static void Info(string category, string message) => Write(LogLevel.Info, category, message, null);
    public static void Warn(string category, string message, Exception? ex = null) => Write(LogLevel.Warn, category, message, ex);
    public static void Error(string category, string message, Exception? ex = null) => Write(LogLevel.Error, category, message, ex);

    /// <summary>The engine's error text can quote the access token it was given; logs must never hold it.</summary>
    internal static string Scrub(string text) => BearerToken.Replace(text, "Bearer ***");

    [System.Text.RegularExpressions.GeneratedRegex(@"Bearer\s+[A-Za-z0-9+/=_\-.]+")]
    private static partial System.Text.RegularExpressions.Regex BearerTokenPattern();

    private static readonly System.Text.RegularExpressions.Regex BearerToken = BearerTokenPattern();

    private static void Write(LogLevel level, string category, string message, Exception? ex)
    {
        var entry = new LogEntry(DateTimeOffset.Now, level, category, Scrub(message), ex is null ? null : Scrub(ex.ToString()));
        lock (Gate)
        {
            Recent.Enqueue(entry);
            while (Recent.Count > 500) Recent.Dequeue();
            var file = CurrentFile;
            if (file is not null)
            {
                try
                {
                    File.AppendAllText(file, JsonSerializer.Serialize(entry) + Environment.NewLine);
                }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }

        Written?.Invoke(entry);
    }
}
