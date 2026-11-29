$source = @"
using System;
using System.Runtime.InteropServices;

public class WinMutexCheck {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr OpenMutex(uint dwDesiredAccess, bool bInheritHandle, string lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool CloseHandle(IntPtr hObject);

    public const uint SYNCHRONIZE = 0x00100000;

    public static bool CheckMutexExists(string name) {
        IntPtr h = OpenMutex(SYNCHRONIZE, false, name);
        if (h != IntPtr.Zero) {
            CloseHandle(h);
            return true;
        }
        return false;
    }
}
"@

Add-Type -TypeDefinition $source

$mutexes = @(
    "com.tori.downloadmanager-sim",
    "Local\\com.tori.downloadmanager-sim",
    "Global\\com.tori.downloadmanager-sim",
    "Local\\TORI_DM_EngineSpawn_cbf29ce484222325"
)

foreach ($m in $mutexes) {
    $exists = [WinMutexCheck]::CheckMutexExists($m)
    Write-Output "Mutex '$m': $exists"
}
