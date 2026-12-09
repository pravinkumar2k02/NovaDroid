using System.Runtime.InteropServices;
using NovaDroid.Core.Logging;

namespace NovaDroid.Core.Hardware;

public sealed record AudioSessionState(float Volume, bool Muted, float Peak);

/// <summary>
/// Controls the engine's entry in the Windows volume mixer, so muting NovaDroid never touches the
/// system volume or other programs. All calls are no-ops while the engine has made no sound yet.
/// </summary>
public static class AudioSessions
{
    public static AudioSessionState? Read(int processId)
    {
        AudioSessionState? state = null;
        Visit(processId, (volume, meter) =>
        {
            volume.GetMasterVolume(out var level);
            volume.GetMute(out var muted);
            var peak = 0f;
            meter?.GetPeakValue(out peak);
            state = state is null
                ? new AudioSessionState(level, muted, peak)
                : state with { Peak = Math.Max(state.Peak, peak) };
        });
        return state;
    }

    public static bool SetMute(int processId, bool muted) => Visit(processId, (volume, _) =>
    {
        var context = Guid.Empty;
        volume.SetMute(muted, ref context);
    });

    public static bool SetVolume(int processId, float level) => Visit(processId, (volume, _) =>
    {
        var context = Guid.Empty;
        volume.SetMasterVolume(Math.Clamp(level, 0f, 1f), ref context);
    });

    private static bool Visit(int processId, Action<ISimpleAudioVolume, IAudioMeterInformation?> action)
    {
        var found = false;
        object? enumerator = null;
        try
        {
            enumerator = Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E"))!);
            var devices = (IMMDeviceEnumerator)enumerator!;
            devices.GetDefaultAudioEndpoint(0 /* render */, 1 /* multimedia */, out var device);
            var managerId = typeof(IAudioSessionManager2).GUID;
            device.Activate(ref managerId, 23 /* CLSCTX_ALL */, IntPtr.Zero, out var activated);
            var manager = (IAudioSessionManager2)activated;
            manager.GetSessionEnumerator(out var sessions);
            sessions.GetCount(out var count);
            for (var i = 0; i < count; i++)
            {
                sessions.GetSession(i, out var session);
                if (session is not IAudioSessionControl2 control) continue;
                control.GetProcessId(out var owner);
                if (owner != processId || session is not ISimpleAudioVolume volume) continue;
                action(volume, session as IAudioMeterInformation);
                found = true;
            }
        }
        catch (Exception ex) when (ex is COMException or InvalidCastException)
        {
            // No audio device, or the audio service is unavailable.
            Log.Debug("audio", $"Windows audio sessions are unavailable: {ex.Message}");
        }
        finally
        {
            if (enumerator is not null) Marshal.ReleaseComObject(enumerator);
        }

        return found;
    }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator
    {
        void EnumAudioEndpoints(int dataFlow, int stateMask, out IntPtr devices);
        void GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDevice
    {
        void Activate(ref Guid id, int context, IntPtr parameters, [MarshalAs(UnmanagedType.IUnknown)] out object result);
    }

    [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioSessionManager2
    {
        void GetAudioSessionControl(IntPtr sessionId, int flags, out IntPtr control);
        void GetSimpleAudioVolume(IntPtr sessionId, int flags, out IntPtr volume);
        void GetSessionEnumerator(out IAudioSessionEnumerator sessions);
    }

    [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioSessionEnumerator
    {
        void GetCount(out int count);
        void GetSession(int index, [MarshalAs(UnmanagedType.IUnknown)] out object session);
    }

    [ComImport, Guid("BFB7FF88-7239-4FC9-8FA2-07C950BE9C6D"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioSessionControl2
    {
        void GetState(out int state);
        void GetDisplayName(out IntPtr name);
        void SetDisplayName(IntPtr name, ref Guid context);
        void GetIconPath(out IntPtr path);
        void SetIconPath(IntPtr path, ref Guid context);
        void GetGroupingParam(out Guid group);
        void SetGroupingParam(ref Guid group, ref Guid context);
        void RegisterAudioSessionNotification(IntPtr events);
        void UnregisterAudioSessionNotification(IntPtr events);
        void GetSessionIdentifier(out IntPtr id);
        void GetSessionInstanceIdentifier(out IntPtr id);
        [PreserveSig] int GetProcessId(out int processId);
    }

    [ComImport, Guid("87CE5498-68D6-44E5-9215-6DA47EF883D8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ISimpleAudioVolume
    {
        void SetMasterVolume(float level, ref Guid context);
        void GetMasterVolume(out float level);
        void SetMute([MarshalAs(UnmanagedType.Bool)] bool muted, ref Guid context);
        void GetMute([MarshalAs(UnmanagedType.Bool)] out bool muted);
    }

    [ComImport, Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioMeterInformation
    {
        void GetPeakValue(out float peak);
    }
}
