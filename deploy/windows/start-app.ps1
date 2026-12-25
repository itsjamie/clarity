# Starts the installed Clarity the way the Start menu does and waits for it to end.
# Use it with the launcher's own checks, which end by themselves:
#   .\start-app.ps1 '--check-runtime'     0 when GStreamer is found and works, otherwise 1
#   .\start-app.ps1 '--install-runtime'   0 when GStreamer is installed and works
# The unpacked files do not show how a package behaves: Windows looks for a packaged
# program's libraries only in the package and in System32, and moves its AppData.
param(
    [Parameter(Mandatory, Position = 0)][string]$Arguments,
    [string]$Name = 'ClarityShare.Desktop.Development',
    [int]$Seconds = 150
)
$ErrorActionPreference = 'Stop'
$package = Get-AppxPackage -Name $Name
if (!$package) { throw "$Name is not installed." }
if (!('Clarity.Activation' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
namespace Clarity {
    [ComImport, Guid("2e941141-7f97-4756-ba1d-9decde894a3d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IApplicationActivationManager {
        int ActivateApplication([MarshalAs(UnmanagedType.LPWStr)] string id, [MarshalAs(UnmanagedType.LPWStr)] string arguments, int options, out uint process);
    }
    [ComImport, Guid("45BA127D-10A8-46EA-8AB7-56EA9078943C")]
    class ApplicationActivationManager { }
    public static class Activation {
        // Opens the process at once: its exit code is gone when the last handle closes.
        // Returns null when it ended even faster.
        public static Process Start(string id, string arguments) {
            uint number;
            int result = ((IApplicationActivationManager)new ApplicationActivationManager()).ActivateApplication(id, arguments, 0, out number);
            Marshal.ThrowExceptionForHR(result);
            try {
                Process process = Process.GetProcessById((int)number);
                IntPtr handle = process.Handle;
                return process;
            } catch (ArgumentException) { return null; } catch (InvalidOperationException) { return null; }
        }
    }
}
'@
}
# The checks can be repeated, so one that ended before its result was readable is.
$process = $null
for ($try = 0; !$process -and $try -lt 10; $try++) {
    $process = [Clarity.Activation]::Start("$($package.PackageFamilyName)!Clarity", $Arguments)
}
if (!$process) { throw "Clarity ended before its result for '$Arguments' could be read." }
if (!$process.WaitForExit($Seconds * 1000)) {
    $process.Kill()
    throw "Clarity did not finish '$Arguments' in $Seconds seconds."
}
$process.ExitCode
