Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Get-Process daily_desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\daily_desktop.exe"
Start-Sleep -Seconds 8
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class F {
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$script:found = $null
$cb = [F+EnumProc]{
  param($h, $l)
  $sb = New-Object System.Text.StringBuilder 256
  [F]::GetWindowText($h, $sb, 256) | Out-Null
  if ($sb.ToString() -eq "Daily Desktop") { $script:found = $h }
  return $true
}
[F]::EnumWindows($cb, [IntPtr]::Zero) | Out-Null
if ($script:found) {
  Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class P {
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
}
"@
  # 0x0040 = SWP_SHOWWINDOW, 0x0001 = SWP_NOSIZE, 0x0002 = SWP_NOMOVE
  [P]::SetWindowPos($script:found, [IntPtr]::Zero, 0,0,0,0, 0x0040 -bor 0x0001 -bor 0x0002) | Out-Null
  Start-Sleep -Seconds 1
  Write-Output ("Daily Desktop handle=" + $script:found + " after SetWindowPos SWP_SHOWWINDOW visible=" + [F]::IsWindowVisible($script:found))
} else {
  Write-Output "Daily Desktop window NOT FOUND by title"
}
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
$out = "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\desktop-capture.png"
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output ("saved " + $out)
