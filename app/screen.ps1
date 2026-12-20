Add-Type -AssemblyName System.Windows.Forms
$screen = [System.Windows.Forms.Screen]::PrimaryScreen
Write-Output ("Bounds=" + $screen.Bounds.ToString())
Write-Output ("WorkingArea=" + $screen.WorkingArea.ToString())
$dpi = (Get-ItemProperty 'HKCU:\Control Panel\Desktop\WindowMetrics' -Name AppliedDPI -ErrorAction SilentlyContinue).AppliedDPI
Write-Output ("AppliedDPI=" + $dpi)
