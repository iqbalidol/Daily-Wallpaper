Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

# Start the app if not already running
$proc = Get-Process daily_desktop -ErrorAction SilentlyContinue
if (-not $proc) {
    Start-Process "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\daily_desktop.exe"
    Start-Sleep -Seconds 6
    $proc = Get-Process daily_desktop -ErrorAction SilentlyContinue
}
if (-not $proc) { Write-Output "APP NOT RUNNING"; exit 1 }

Write-Output ("Running PID=" + $proc.Id + " MainWindowTitle='" + $proc.MainWindowTitle + "' Handle=" + $proc.MainWindowHandle)

# Bring to front and capture the primary screen
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
$out = "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\desktop-capture.png"
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output ("saved " + $out + " (" + $b.Width + "x" + $b.Height + ")")

# Also report the window's real position/size via user32
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class U {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$r = New-Object U+RECT
[U]::GetWindowRect($proc.MainWindowHandle, [ref]$r) | Out-Null
$vis = [U]::IsWindowVisible($proc.MainWindowHandle)
Write-Output ("WindowRect L=" + $r.Left + " T=" + $r.Top + " R=" + $r.Right + " B=" + $r.Bottom + " visible=" + $vis)
