using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Avalonia;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;

namespace NovaDroid.App;

internal static class Program
{
    [STAThread]
    public static int Main(string[] args)
    {
        var layout = PortableLayout.Locate();
        try
        {
            layout.EnsureDirectories();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Message($"NovaDroid cannot write to its own folder:\n{layout.Root}\n\n{ex.Message}\n\nMove it to a folder you can write to, such as D:\\NovaDroid.");
            return 1;
        }

        Log.Initialize(layout.LogsDir);
        AppDomain.CurrentDomain.UnhandledException += (_, e) => RecordCrash(layout, e.ExceptionObject as Exception);
        TaskScheduler.UnobservedTaskException += (_, e) =>
        {
            Log.Error("app", "A background task failed", e.Exception);
            e.SetObserved();
        };

        // One window per portable folder; two copies of the folder can run side by side.
        var key = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(layout.Root.ToUpperInvariant())))[..16];
        using var mutex = new Mutex(true, $@"Local\NovaDroid-{key}", out var first);
        if (!first)
        {
            Message("NovaDroid is already open from this folder.");
            return 0;
        }

        Log.Info("app", $"NovaDroid {typeof(Program).Assembly.GetName().Version} starting");
        try
        {
            AppServices.Initialize(layout);
            return BuildAvaloniaApp().StartWithClassicDesktopLifetime(args);
        }
        catch (Exception ex)
        {
            RecordCrash(layout, ex);
            Message($"NovaDroid stopped because of an error:\n\n{ex.Message}\n\nA report was saved in {layout.CrashDir}.");
            return 1;
        }
        finally
        {
            AppServices.Shutdown();
        }
    }

    public static AppBuilder BuildAvaloniaApp() =>
        AppBuilder.Configure<App>().UsePlatformDetect().WithInterFont().LogToTrace();

    /// <summary>Crash reports stay on this PC.</summary>
    internal static void RecordCrash(PortableLayout layout, Exception? exception)
    {
        Log.Error("app", "Unhandled error", exception);
        try
        {
            File.WriteAllText(Path.Combine(layout.CrashDir, $"{DateTime.Now:yyyyMMdd-HHmmss}-app.txt"),
                $"NovaDroid crash report (stored locally only)\n{DateTimeOffset.Now:O}\n\n{exception}");
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int MessageBox(IntPtr owner, string text, string caption, uint type);

    private static void Message(string text) => _ = MessageBox(IntPtr.Zero, text, "NovaDroid", 0x30);
}
