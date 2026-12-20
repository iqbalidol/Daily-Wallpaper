Add-Type -TypeDefinition @"
using System; using System.Text; using System.Runtime.InteropServices;
public class Z {
 [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
 public delegate bool EnumProc(IntPtr h, IntPtr l);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
 public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$cb = [Z+EnumProc]{ param($h,$l)
 $r=New-Object Z+RECT; [Z]::GetWindowRect($h,[ref]$r)|Out-Null
 $w = $r.Right-$r.Left; $ht = $r.Bottom-$r.Top
 $vis = [Z]::IsWindowVisible($h)
 if ($vis -and $w -le 20 -and $ht -le 20 -and $w -gt 0) {
   $t=New-Object System.Text.StringBuilder 256; [Z]::GetWindowText($h,$t,256)|Out-Null
   $procId=0; [Z]::GetWindowThreadProcessId($h,[ref]$procId)|Out-Null
   $pname = (Get-Process -Id $procId -ErrorAction SilentlyContinue).ProcessName
   Write-Output ("tiny vis window: " + $w + "x" + $ht + " pid=" + $procId + " (" + $pname + ") title='" + $t.ToString() + "'")
 }
 return $true }
[Z]::EnumWindows($cb,[IntPtr]::Zero)|Out-Null
Write-Output "scan done"
