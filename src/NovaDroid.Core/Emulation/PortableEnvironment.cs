using System.Diagnostics;
using System.Net;
using System.Net.NetworkInformation;
using NovaDroid.Core.Paths;

namespace NovaDroid.Core.Emulation;

/// <summary>
/// Environment for every child process, pointing Android tooling at folders inside the portable
/// directory instead of the Windows user profile, and at a private adb server.
/// </summary>
public static class PortableEnvironment
{
    public static void Apply(ProcessStartInfo start, PortableLayout layout, int adbServerPort)
    {
        var home = Path.Combine(layout.UserDir, "home");
        Directory.CreateDirectory(layout.EngineTempDir);
        Directory.CreateDirectory(home);

        var env = start.Environment;
        env["ANDROID_SDK_ROOT"] = layout.AndroidDir;
        env["ANDROID_HOME"] = layout.AndroidDir;
        env["ANDROID_AVD_HOME"] = layout.AvdHome;
        env["ANDROID_USER_HOME"] = layout.UserDir;
        env["ANDROID_EMULATOR_HOME"] = layout.UserDir;
        env["ANDROID_ADB_SERVER_PORT"] = adbServerPort.ToString();
        // Do not let our adb server attach to emulators belonging to other tools.
        env["ADB_LOCAL_TRANSPORT_MAX_PORT"] = "5553";
        env["TEMP"] = layout.EngineTempDir;
        env["TMP"] = layout.EngineTempDir;
        env["LOCALAPPDATA"] = layout.LocalAppDataDir;
        env["USERPROFILE"] = home;
        env["HOME"] = home;
        env.Remove("ANDROID_SERIAL");
    }

    public static IReadOnlyList<string> DiscoveryDirectories(PortableLayout layout) =>
    [
        Path.Combine(layout.EngineTempDir, "avd", "running"),
        Path.Combine(layout.UserDir, "avd", "running"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Temp", "avd", "running"),
    ];

    public static HashSet<int> PortsInUse()
    {
        var properties = IPGlobalProperties.GetIPGlobalProperties();
        return properties.GetActiveTcpListeners().Select(e => e.Port).ToHashSet();
    }

    public static int FindFreePort(int first, int step = 1, int width = 1)
    {
        var used = PortsInUse();
        for (var port = first; port < first + 2000; port += step)
            if (Enumerable.Range(port, width).All(p => !used.Contains(p) && CanBind(p)))
                return port;
        throw new NovaDroidException("No free local network port was found.", "Close other emulators or restart the PC.");
    }

    private static bool CanBind(int port)
    {
        try
        {
            var listener = new System.Net.Sockets.TcpListener(IPAddress.Loopback, port);
            listener.Start();
            listener.Stop();
            return true;
        }
        catch (System.Net.Sockets.SocketException)
        {
            return false;
        }
    }
}
