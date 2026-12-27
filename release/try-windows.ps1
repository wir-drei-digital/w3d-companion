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

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Picture([string]$name) {
    $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $bitmap = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $bitmap.Save((Join-Path $Pictures "$name.png"))
    $graphics.Dispose(); $bitmap.Dispose()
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
Start-Sleep 6
Picture '1-installer'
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
function Open-Window([string]$name) {
    # The page can be read and photographed through the debugging port of WebView2.
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9222'
    $window = Start-Process $app -PassThru
    foreach ($i in 1..60) {
        Start-Sleep 1
        $window.Refresh()
        if ($window.HasExited) { throw "FAILED: the window ended with $($window.ExitCode)" }
        if ($window.MainWindowHandle -ne 0) { break }
    }
    Check ($window.MainWindowHandle -ne 0) "the window is open, title «$($window.MainWindowTitle)»"
    & node "$root/app/scripts/try-window.mjs" $name (Join-Path $Pictures "$name-page.png")
    $read = $LASTEXITCODE
    Picture $name
    Check ($read -eq 0) "the page of the window can be read ($name)"
    $window
}

function Close-Window($window) {
    [void]$window.CloseMainWindow()
    Check ($window.WaitForExit(15000)) 'the window closes'
}

$window = Open-Window '2-first'
$placed = Join-Path $HOME '.icm\bin\w3d.exe'
Check (Test-Path $placed) 'the window laid the command into .icm\bin'
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
Check (($userPath -split ';')[0] -eq (Split-Path $placed)) 'and that folder stands first in the path of the user'
Close-Window $window

$said = Ask $placed @('workspace', 'use', "$root\examples\muster-icm")
Check ($said.Code -eq 0) 'the command takes the example workspace'
$said = Ask $placed @('status')
Check ($said.Code -eq 0) 'status of the example workspace'
$window = Open-Window '3-workspace'
Close-Window $window

# --- away again -------------------------------------------------------------
$done = Start-Process (Join-Path $folder 'uninstall.exe') -ArgumentList '/S' -PassThru -Wait
foreach ($i in 1..30) { if (-not (Test-Path $app)) { break }; Start-Sleep 1 }
Check (-not (Test-Path $app) -and -not (Test-Path $command)) 'the uninstaller took both programs away'
Write-Host "left behind: folder $(Test-Path $folder), .icm\bin\w3d.exe $(Test-Path $placed)"
