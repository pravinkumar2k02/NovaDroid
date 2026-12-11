using NovaDroid.Core.Config;
using NovaDroid.Core.Logging;
using NovaDroid.Core.Paths;
using NovaDroid.Core.Runtime;
using NovaDroid.E2E;

// End-to-end checks against a real engine.
//   NovaDroid.E2E <portable-root> setup [image-id]
//       Downloads the runtime. Only for someone who has already accepted Google's SDK licence.
//   NovaDroid.E2E <portable-root> run --apk <testapp.apk> [--image <id>] [--only a,b,c]
//       Boots Android and runs the checks. Writes data\e2e-results.md.
if (args.Length < 2)
{
    Console.WriteLine("usage: NovaDroid.E2E <portable-root> <setup|run> [options]");
    return 2;
}

var layout = new PortableLayout(args[0]);
layout.EnsureDirectories();
Log.Initialize(layout.LogsDir);
Log.Written += e => { if (e.Level >= LogLevel.Warn) Console.WriteLine($"    [{e.Level}] {e.Category}: {Short(e.Message)}"); };
var store = new ConfigStore(layout);

string? Option(string name)
{
    var index = Array.IndexOf(args, name);
    return index >= 0 && index + 1 < args.Length ? args[index + 1] : null;
}

static string Short(string text) => text.Length > 260 ? text[..260] + "…" : text;

const string DefaultImage = "system-images;android-36;default;x86_64";

switch (args[1])
{
    case "setup":
    {
        var imageId = args.Length > 2 ? args[2] : DefaultImage;
        var manifest = RuntimeManifest.Load(layout);
        var installer = new RuntimeInstaller(layout, manifest);
        if (manifest.Images.All(i => i.Id != imageId))
        {
            var published = await installer.FetchImagesAsync(CancellationToken.None);
            ImageCatalog.Save(layout, published);
            manifest.Add(published);
            Console.WriteLine($"Google lists {published.Count} images");
        }

        if (manifest.Images.All(i => i.Id != imageId)) { Console.WriteLine($"unknown image {imageId}"); return 2; }
        var missing = manifest.Missing(layout, imageId);
        Console.WriteLine($"missing packages: {string.Join(", ", missing.Select(p => p.Id))}");
        if (missing.Count == 0) return 0;
        var licenses = await installer.FetchLicensesAsync(missing, CancellationToken.None);
        foreach (var license in licenses) Console.WriteLine($"licence {license.Id}: {license.Text.Length} characters");
        var settings = store.LoadSettings();
        foreach (var license in licenses) RuntimeInstaller.Accept(settings, license);
        store.SaveSettings(settings);
        var last = "";
        var progress = new SyncProgress<InstallProgress>(p =>
        {
            var line = $"{p.Package.Id} {p.Stage} {(p.Total > 0 ? p.Completed * 4 / p.Total * 25 : 0)}%";
            if (line == last) return;
            last = line;
            Console.WriteLine("  " + line);
        });
        var watch = System.Diagnostics.Stopwatch.StartNew();
        await installer.InstallAsync(missing, settings, licenses, progress, CancellationToken.None);
        Console.WriteLine($"PASS setup in {watch.Elapsed.TotalSeconds:0}s");
        return 0;
    }

    case "run":
    {
        var apk = Option("--apk");
        if (apk is null || !File.Exists(apk))
        {
            Console.WriteLine("--apk <path to nova-testapp.apk> is required (build it with scripts\\build-guest.ps1)");
            return 2;
        }

        var only = Option("--only")?.Split(',').ToHashSet(StringComparer.OrdinalIgnoreCase);
        var suite = new Suite(layout, store, Option("--image") ?? DefaultImage, Path.GetFullPath(apk), only);
        return await suite.RunAsync();
    }

    case "debug":
    {
        // Boots once, runs each remaining argument as an Android shell command, then shuts down.
        var suite = new Suite(layout, store, Option("--image") ?? DefaultImage, "", null);
        return await suite.DebugAsync(args.Skip(2).ToArray());
    }

    default:
        Console.WriteLine("unknown command");
        return 2;
}

namespace NovaDroid.E2E
{
    internal sealed class SyncProgress<T>(Action<T> report) : IProgress<T>
    {
        public void Report(T value) => report(value);
    }
}
