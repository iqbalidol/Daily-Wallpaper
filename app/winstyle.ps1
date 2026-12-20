Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern long GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$cb = [W+EnumProc]{
  param($h, $l)
  $t = New-Object System.Text.StringBuilder 256
  [W]::GetWindowText($h, $t, 256) | Out-Null
  if ($t.ToString() -like "Daily Desktop*") {
    $c = New-Object System.Text.StringBuilder 256
    [W]::GetClassName($h, $c, 256) | Out-Null
    $style = [W]::GetWindowLong($h, -16)   # GWL_STYLE
    $ex = [W]::GetWindowLong($h, -20)      # GWL_EXSTYLE
    $r = New-Object W+RECT
    [W]::GetWindowRect($h, [ref]$r) | Out-Null
    Write-Output ("class='" + $c.ToString() + "' vis=" + [W]::IsWindowVisible($h) + " style=0x" + ("{0:X8}" -f $style) + " ex=0x" + ("{0:X8}" -f $ex) + " rect=" + ($r.Right-$r.Left) + "x" + ($r.Bottom-$r.Top) + " @" + $r.Left + "," + $r.Top)
  }
  return $true
}
[W]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
