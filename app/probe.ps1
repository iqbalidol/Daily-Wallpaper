param([string]$Exe = "diag", [int]$Wait = 5)
Get-Process diag -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process daily_desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\$Exe.exe"
Start-Sleep -Seconds $Wait
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class V2 {
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern long GetWindowLong(IntPtr h, int i);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$cb = [V2+EnumProc]{
  param($h, $l)
  $t = New-Object System.Text.StringBuilder 256
  [V2]::GetWindowText($h, $t, 256) | Out-Null
  $title = $t.ToString()
  if ($title -like "*bisect*") {
    $c = New-Object System.Text.StringBuilder 256
    [V2]::GetClassName($h, $c, 256) | Out-Null
    $r = New-Object V2+RECT
    [V2]::GetWindowRect($h, [ref]$r) | Out-Null
    $style = [V2]::GetWindowLong($h, -16)
    Write-Output ("[" + $Exe + "] title='" + $title + "' class='" + $c.ToString() + "' vis=" + [V2]::IsWindowVisible($h) + " style=0x" + ("{0:X8}" -f $style) + " rect=" + ($r.Right-$r.Left) + "x" + ($r.Bottom-$r.Top) + " @" + $r.Left + "," + $r.Top)
  }
  return $true
}
[V2]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
Write-Output "probe done"