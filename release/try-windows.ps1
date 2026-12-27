# Installs the built installer as a person without admin rights would get it,
# opens the window, asks the command, uninstalls. For a throwaway machine only
# (the runner of GitHub): it changes the home and the path of the user.
param([Parameter(Mandatory)][string]$Pictures)

$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Only on a runner of GitHub: this changes the home of the user.' }
$root = Split-Path $PSScriptRoot
New-Item -ItemType Directory -Force $Pictures | Out-Null
$Pictures = (Resolve-Path $Pictures).Path

function Check([bool]$ok, [string]$what) {
    if (-not $ok) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}

Add-Type -AssemblyName System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class Win {
    delegate bool Each(IntPtr window, IntPtr _);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr _);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr target, uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    public struct Rect { public int Left, Top, Right, Bottom; }

    // Every console window that shows up while it watches, even for a moment.
    static readonly Dictionary<IntPtr, string> seen = new();
    static Thread thread;
    static volatile bool on;

    static void Look(bool note) {
        EnumWindows((window, _) => {
            if (!IsWindowVisible(window) || seen.ContainsKey(window)) return true;
            var name = new StringBuilder(256);
            GetClassName(window, name, 256);
            if (name.ToString() is "ConsoleWindowClass" or "CASCADIA_HOSTING_WINDOW_CLASS") {
                var title = new StringBuilder(256);
                GetWindowText(window, title, 256);
                seen[window] = note ? title.ToString() : null;
            }
            return true;
        }, IntPtr.Zero);
    }

    public static void Watch() {
        seen.Clear();
        Look(false);
        on = true;
        thread = new Thread(() => { while (on) { Look(true); Thread.Sleep(5); } }) { IsBackground = true };
        thread.Start();
    }

    public static string[] Stop() {
        on = false;
        thread.Join();
        var found = new List<string>();
        foreach (var title in seen.Values) if (title != null) found.Add(title);
        return found.ToArray();
    }
}
'@

# Only the window itself, never the screen around it.
function Picture([IntPtr]$handle, [string]$name) {
    $rect = [Win+Rect]::new()
    [void][Win]::GetWindowRect($handle, [ref]$rect)
    $bitmap = [System.Drawing.Bitmap]::new($rect.Right - $rect.Left, $rect.Bottom - $rect.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $target = $graphics.GetHdc()
    [void][Win]::PrintWindow($handle, $target, 2)
    $graphics.ReleaseHdc($target)
    $bitmap.Save((Join-Path $Pictures "$name.png"))
    $graphics.Dispose(); $bitmap.Dispose()
}

function Wait-Window($process) {
    foreach ($i in 1..60) {
        $process.Refresh()
        if ($process.HasExited) { throw "FAILED: the program ended with $($process.ExitCode)" }
        if ($process.MainWindowHandle -ne 0) { return }
        Start-Sleep 1
    }
    throw 'FAILED: no window after 60 s'
}

# What a screen reader finds in the window: how this reads and presses.
$anything = [System.Windows.Automation.Condition]::TrueCondition
$below = [System.Windows.Automation.TreeScope]::Descendants
function Parts($process) {
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
    @($window.FindAll($below, $anything))
}
function Wait-Text($process, [string]$text, [int]$seconds = 60) {
    $until = (Get-Date).AddSeconds($seconds)
    do {
        $names = @(Parts $process | ForEach-Object { try { $_.Current.Name } catch { } } | Where-Object { $_ })
        if ($names -match [regex]::Escape($text)) { Write-Host "ok: the window says «$text»"; return }
        Start-Sleep 1
    } while ((Get-Date) -lt $until)
    Picture $process.MainWindowHandle 'failed'
    throw "FAILED: the window does not say «$text», but:`n$($names -join "`n")"
}
# Presses the button in the row of a tool.
function Press($process, [string]$row, [string]$button) {
    $list = Parts $process | Where-Object {
        $_.Current.Name -eq $row -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem }
    $found = @($list | ForEach-Object { $_.FindAll($below, $anything) } | Where-Object { $_.Current.Name -eq $button })
    if (-not $found) { throw "FAILED: no button «$button» in the row «$row»" }
    $found[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Write-Host "pressed: «$button» in the row «$row»"
}

# Runs the command and gives output and exit code; the caller judges both.
function Ask([string]$program, [string[]]$arguments) {
    $ErrorActionPreference = 'Continue'
    $text = (& $program @arguments 2>&1 | ForEach-Object { "$_" }) -join "`n"
    Write-Host "> $(Split-Path -Leaf $program) $($arguments -join ' ')  [exit $LASTEXITCODE]`n$text"
    [pscustomobject]@{ Text = $text; Code = $LASTEXITCODE }
}

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$version = (Get-Content "$root/app/package.json" -Raw | ConvertFrom-Json).version

# --- the installer ----------------------------------------------------------
$setup = @(Get-ChildItem "$root/target/release/bundle/nsis/*-setup.exe")
Check ($setup.Count -eq 1) "one installer: $($setup.Name)"
$setup = $setup[0]
Write-Host ("size: {0:N0} bytes, signature: {1}" -f $setup.Length, (Get-AuthenticodeSignature $setup.FullName).Status)

# What a person sees first. Closed again before anything is installed.
$asked = Start-Process $setup.FullName -PassThru
Wait-Window $asked
Start-Sleep 2
Picture $asked.MainWindowHandle '1-installer'
Stop-Process -Id $asked.Id -Force
$asked.WaitForExit()

$done = Start-Process $setup.FullName -ArgumentList '/S' -PassThru -Wait
Check ($done.ExitCode -eq 0) 'the silent installation ends with 0'
$entry = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' |
    Where-Object DisplayName -eq 'w3d-companion'
Check ($null -ne $entry) 'installed for the current user'
$folder = $entry.InstallLocation.Trim('"')
Write-Host "folder: $folder, publisher: $($entry.Publisher), version: $($entry.DisplayVersion)"
Check ($folder.StartsWith($env:LOCALAPPDATA)) 'the folder lies in the home of the user'
Get-ChildItem $folder | Format-Table Name, Length | Out-String | Write-Host
$app = Join-Path $folder 'w3d-companion.exe'
$command = Join-Path $folder 'w3d-cli.exe'

# --- the command beside the window ------------------------------------------
$said = Ask $command @('--version')
Check ($said.Code -eq 0 -and $said.Text.Trim() -eq "w3d $version") 'the command names its version'
$said = Ask $command @('status')
Check ($said.Code -eq 1 -and $said.Text.Contains('w3d workspace use')) 'status says how to choose a workspace'

# --- the window -------------------------------------------------------------
$window = Start-Process $app -PassThru
Wait-Window $window
Check ($window.MainWindowTitle -eq 'w3d') 'the window is open'
Wait-Text $window 'Womit möchtest du arbeiten?'
Picture $window.MainWindowHandle '2-first'
$placed = Join-Path $HOME '.icm\bin\w3d.exe'
Check (Test-Path $placed) 'the window laid the command into .icm\bin'
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
Check (($userPath -split ';')[0] -eq (Split-Path $placed)) 'that folder stands first in the path of the user'
[void]$window.CloseMainWindow()
Check ($window.WaitForExit(15000)) 'the window closes'

$workspace = Join-Path $HOME 'Muster ICM'
Copy-Item -Recurse "$root/examples/muster-icm" $workspace
$said = Ask $placed @('workspace', 'use', $workspace)
Check ($said.Code -eq 0) 'the command takes the example workspace'

# Opened as a person does, not from a terminal.
$window = Start-Process $app -PassThru
Wait-Window $window
Wait-Text $window 'Outlook'
Picture $window.MainWindowHandle '3-workspace'
[Win]::Watch()
Press $window 'Outlook' 'Installieren'
Wait-Text $window '.icm\bin\m365.exe' 120
$consoles = [Win]::Stop()
Picture $window.MainWindowHandle '4-installed'
Check (Test-Path (Join-Path $HOME '.icm\bin\m365.exe')) 'the window installed a tool'
$said = Ask $placed @('status')
Check ($said.Code -eq 0) 'the command sees the same'
[void]$window.CloseMainWindow()
Check ($window.WaitForExit(15000)) 'the window closes'

# --- away again -------------------------------------------------------------
$done = Start-Process (Join-Path $folder 'uninstall.exe') -ArgumentList '/S' -PassThru -Wait
foreach ($i in 1..30) { if (-not (Test-Path $app)) { break }; Start-Sleep 1 }
Check (-not (Test-Path $app) -and -not (Test-Path $command)) 'the uninstaller took both programs away'
Write-Host "left behind: folder $(Test-Path $folder), .icm\bin\w3d.exe $(Test-Path $placed)"

# --- what the person must not see --------------------------------------------
Check ($consoles.Count -eq 0) "no console window opened while the tool was installed: $($consoles.Count) $($consoles -join ', ')"
