[Version]
Class=IEXPRESS
SEDVersion=3
[Options]
PackagePurpose=InstallApp
ShowInstallProgramWindow=1
HideExtractAnimation=0
UseLongFileName=1
InsideCompressed=0
CAB_FixedSize=0
CAB_ResvCodeSigning=0
RebootMode=N
InstallPrompt=%InstallPrompt%
DisplayLicense=%DisplayLicense%
FinishMessage=%FinishMessage%
TargetName=%TargetName%
FriendlyName=%FriendlyName%
AppLaunched=%AppLaunched%
PostInstallCmd=%PostInstallCmd%
AdminQuietInstCmd=%AdminQuietInstCmd%
UserQuietInstCmd=%UserQuietInstCmd%
SourceFiles=SourceFiles
[Strings]
InstallPrompt=Install Daily Desktop? It will be placed in your Programs folder and can start with Windows.
DisplayLicense=
FinishMessage=Daily Desktop is installed. It will open now — the X button keeps it running in the tray.
TargetName=C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\dist\DailyDesktop-Setup.exe
FriendlyName=Daily Desktop Setup
AppLaunched=cmd /c "if not exist \"%LOCALAPPDATA%\Programs\DailyDesktop\" mkdir \"%LOCALAPPDATA%\Programs\DailyDesktop\" && copy /y daily_desktop.exe \"%LOCALAPPDATA%\Programs\DailyDesktop\daily_desktop.exe\" && copy /y feed.json \"%LOCALAPPDATA%\Programs\DailyDesktop\feed.json\" && start \"\" \"%LOCALAPPDATA%\Programs\DailyDesktop\daily_desktop.exe\""
PostInstallCmd=<None>
AdminQuietInstCmd=
UserQuietInstCmd=
FILE0="daily_desktop.exe"
FILE1="feed.json"
[SourceFiles]
SourceFiles0=C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\target\release\
SourceFiles1=C:\Users\i\OneDrive\Documents\Craft Anything\bingwallpaper\app\
[SourceFiles0]
%FILE0%=
[SourceFiles1]
%FILE1%=
