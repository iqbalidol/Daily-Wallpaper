Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Get-Process diag -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process daily_desktop -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Start-Process "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\debug\diag.exe"
Start-Sleep -Seconds 4
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
$out = "C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\bisect-cap.png"
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "captured bisect-cap.png"
# report any window with 'bisect' title and its visibility via EnumWindows
Add-Type -TypeDefinition @"
using System; using System.Text; using System.Runtime.InteropServices;
public class Q {
 [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
 public delegate bool EnumProc(IntPtr h, IntPtr l);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
 public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$cb = [Q+EnumProc]{ param($h,$l)
 $t = New-Object System.Text.StringBuilder 256; [Q]::GetWindowText($h,$t,256)|Out-Null
 if ($t.ToString() -like "*bisect*") { $r=New-Object Q+RECT; [Q]::GetWindowRect($h,[ref]$r)|Out-Null; Write-Output ("bisect vis=" + [Q]::IsWindowVisible($h) + " rect=" + ($r.Right-$r.Left)+"x"+($r.Bottom-$r.Top)) }
 return $true }
[Q]::EnumWindows($cb,[IntPtr]::Zero)|Out-Null
