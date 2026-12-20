param([string]$Mode = "plain")
Add-Type -AssemblyName System.Windows.Forms

Get-Process daily_desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

$exe = "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\daily_desktop.exe"
if ($Mode -eq "tray") { Start-Process $exe -ArgumentList "--tray" } else { Start-Process $exe }
Start-Sleep -Seconds 8

Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class U {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@

$proc = Get-Process daily_desktop -ErrorAction SilentlyContinue
if (-not $proc) { Write-Output "MODE=$Mode APP NOT RUNNING"; exit 1 }
$pids = @{}
foreach ($p in $proc) { $pids[[uint32]$p.Id] = $true }

$results = New-Object System.Collections.ArrayList
$cb = [U+EnumProc]{
  param($h, $l)
  $pid2 = 0
  [U]::GetWindowThreadProcessId($h, [ref]$pid2) | Out-Null
  if ($pids.ContainsKey($pid2)) {
    $sb = New-Object System.Text.StringBuilder 256
    [U]::GetWindowText($h, $sb, 256) | Out-Null
    $r = New-Object U+RECT
    [U]::GetWindowRect($h, [ref]$r) | Out-Null
    $vis = [U]::IsWindowVisible($h)
    [void]$results.Add("h=$h vis=$vis rect=" + ($r.Right-$r.Left) + "x" + ($r.Bottom-$r.Top) + " @" + $r.Left + "," + $r.Top + " title='" + $sb.ToString() + "'")
  }
  return $true
}
[U]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
Write-Output "MODE=$Mode windows:"
$results | ForEach-Object { Write-Output $_ }

