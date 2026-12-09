using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using NovaDroid.Core.Hardware;
using NovaDroid.Core.Logging;

namespace NovaDroid.Core.Emulation;

/// <summary>
/// A Windows job that kills its processes when closed, so NovaDroid never leaves an engine or
/// helper running in the background, even if NovaDroid itself crashes.
/// </summary>
public sealed class ProcessJob : IDisposable
{
    private const uint KillOnJobClose = 0x2000;
    private const int ExtendedLimitInformation = 9;
    private IntPtr _handle;

    public ProcessJob()
    {
        _handle = NativeMethods.CreateJobObject(IntPtr.Zero, null);
        if (_handle == IntPtr.Zero) throw new Win32Exception();
        var info = new NativeMethods.JobObjectExtendedLimitInformation
        {
            BasicLimitInformation = new NativeMethods.JobObjectBasicLimitInformation { LimitFlags = KillOnJobClose },
        };
        if (!NativeMethods.SetInformationJobObject(_handle, ExtendedLimitInformation, ref info,
                (uint)Marshal.SizeOf<NativeMethods.JobObjectExtendedLimitInformation>()))
            throw new Win32Exception();
    }

    public void Add(Process process)
    {
        if (!NativeMethods.AssignProcessToJobObject(_handle, process.Handle) && !process.HasExited)
            Log.Warn("process", $"Process {process.Id} could not be added to the job (error {Marshal.GetLastWin32Error()})");
    }

    public bool Contains(Process process)
    {
        try
        {
            return NativeMethods.IsProcessInJob(process.Handle, _handle, out var inJob) && inJob;
        }
        catch (Exception ex) when (ex is Win32Exception or InvalidOperationException)
        {
            return false;
        }
    }

    public void Dispose()
    {
        if (_handle == IntPtr.Zero) return;
        NativeMethods.CloseHandle(_handle);
        _handle = IntPtr.Zero;
    }

    /// <summary>
    /// Windows 11 slows window-less processes (EcoQoS), especially on battery, which made Android
    /// boot several times slower in testing. This opts one of our own processes out.
    /// </summary>
    public static void DisablePowerThrottling(Process process)
    {
        try
        {
            var state = new NativeMethods.ProcessPowerThrottlingState
            {
                Version = 1,
                ControlMask = 0x1 | 0x4, // execution speed, ignore timer resolution
                StateMask = 0,
            };
            const int processPowerThrottling = 4;
            if (!NativeMethods.SetProcessInformation(process.Handle, processPowerThrottling, ref state,
                    (uint)Marshal.SizeOf<NativeMethods.ProcessPowerThrottlingState>()))
                Log.Debug("process", $"Power throttling could not be changed for {process.Id}");
        }
        catch (Exception ex) when (ex is Win32Exception or InvalidOperationException)
        {
            Log.Debug("process", $"Power throttling could not be changed: {ex.Message}");
        }
    }
}
