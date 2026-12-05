# Helpers for reaching the development machine (Hyper-V VM or laptop) from Windows.
# The Hyper-V "Default Switch" network is not reachable from WSL, so SSH/SCP is done from Windows.
#   .\dev.ps1 status <host>     -> status summary
#   .\dev.ps1 ssh <host> [cmd]  -> run a command / open a shell
#   .\dev.ps1 deploy <host>     -> build the Linux shell in WSL, send it, restart
# Note: PowerShell 5.1 mangles double quotes in arguments passed to native commands, so
# remote commands are sent as files and run with "bash /tmp/<file>".
param([Parameter(Mandatory)][string]$Action, [Parameter(Mandatory)][string]$HostName, [string]$Cmd)
$ErrorActionPreference = 'Stop'
# UTF-8 both ways, so Turkish text in remote commands and their output is not turned into mojibake.
$OutputEncoding = [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
$Key = "$env:USERPROFILE\.ssh\os_dev"
$Ssh = "$env:WINDIR\System32\OpenSSH\ssh.exe"
$Scp = "$env:WINDIR\System32\OpenSSH\scp.exe"
$Opts = @('-i', $Key, '-o', 'StrictHostKeyChecking=no', '-o', 'UserKnownHostsFile=NUL', '-o', 'LogLevel=ERROR', '-o', 'ConnectTimeout=5')
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path

function Send-RemoteScript([string]$Name) {
  # Copies image\$Name to /tmp/$Name on the machine, without CRLF.
  $tmp = Join-Path $env:TEMP $Name
  $text = (Get-Content -Raw -Encoding UTF8 "$Here\$Name").Replace("`r", '')
  [IO.File]::WriteAllText($tmp, $text, (New-Object Text.UTF8Encoding $false))
  & $Scp @Opts $tmp "cnr@${HostName}:/tmp/$Name"
}

function Invoke-RemoteScript([string]$Spec) {
  # $Spec: "script.sh [arguments]".
  $parts = $Spec -split ' ', 2
  $Name = $parts[0]
  $ScriptArgs = if ($parts.Count -gt 1) { ' ' + $parts[1] } else { '' }
  Send-RemoteScript $Name
  & $Ssh @Opts "cnr@$HostName" "bash /tmp/$Name$ScriptArgs"
}

switch ($Action) {
  'status' { Invoke-RemoteScript 'remote-status.sh' }
  'run' { Invoke-RemoteScript $Cmd }   # .\dev.ps1 run <host> <script name in the image folder>
  'sync' {
    # Install the contents of image\rootfs on the running machine (without rebuilding the image).
    $tar = Join-Path $env:TEMP 'rootfs.tar'
    tar -cf $tar -C "$Here\rootfs" .
    & $Scp @Opts $tar "cnr@${HostName}:/tmp/rootfs.tar"
    Invoke-RemoteScript 'remote-apply-rootfs.sh'
    # Machines set up before the move to /usr: link the old /usr/local names to the new paths.
    Invoke-RemoteScript 'remote-migrate-prefix.sh'
  }
  'clip' {   # .\dev.ps1 clip <host> -> Windows clipboard text into the machine's Wayland clipboard (Hyper-V can't)
    $text = Get-Clipboard -Raw
    if (-not $text) { throw 'The Windows clipboard has no text.' }
    $tmp = Join-Path $env:TEMP 'os-clip.txt'
    [IO.File]::WriteAllText($tmp, $text, (New-Object Text.UTF8Encoding $false))
    & $Scp @Opts $tmp "cnr@${HostName}:/tmp/os-clip.txt"
    & $Ssh @Opts "cnr@$HostName" 'export XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E "^wayland-[0-9]+$" | head -1); wl-copy < /tmp/os-clip.txt && rm /tmp/os-clip.txt && echo "copied to the machine clipboard"'
    Remove-Item $tmp
  }
  'ssh' {
    if ($Cmd) { & $Ssh @Opts "cnr@$HostName" $Cmd } else { & $Ssh @Opts "cnr@$HostName" }
  }
  'clean' {   # .\dev.ps1 clean x  -> delete stale build dirs and old images (see cleanup.sh)
    wsl -d archlinux -u root -- bash /mnt/c/Users/Cnr/Desktop/os/image/cleanup.sh
  }
  'deploy' {
    # Builds the checkout this script lives in (main or a worktree); $env:OS_TARGET picks the WSL target dir.
    $env:WSL_UTF8 = 1
    $root = Split-Path -Parent $Here
    $wslRoot = '/mnt/' + $root.Substring(0, 1).ToLower() + $root.Substring(2).Replace('\', '/')
    $target = if ($env:OS_TARGET) { $env:OS_TARGET } else { '/home/cnr/os-proto/target-linux' }
    wsl -d archlinux -u cnr --cd /home/cnr -- env OS_ROOT=$wslRoot OS_TARGET=$target bash "$wslRoot/image/build-shell-linux.sh"
    $rel = '\\wsl.localhost\archlinux' + $target.Replace('/', '\') + '\release'
<<<<<<< HEAD
    foreach ($b in "os-shell", "os-mcp", "os-term", "os-files", "os-settings", "os-agents", "os-scroll", "os-note", "os-ws", "os-backdrop", "os-proof", "os-update", "os-stt", "os-bell", "os-bay", "os-view", "os-monitor", "os-disk") {
=======
    foreach ($b in "os-shell", "os-mcp", "os-term", "os-files", "os-settings", "os-agents", "os-scroll", "os-note", "os-ws", "os-backdrop", "os-proof", "os-update", "os-stt", "os-bell", "os-bay", "os-view", "os-monitor", "os-snap") {
>>>>>>> 665469f (Capture runs through os-snap; satty is gone: a shot taken in the shell's picker (Print) is saved and copied as before, then opens in os-snap instead of its card; the card's Edit key opens os-snap (the instant Shift+Print and Super+Print shots keep their card). os-ctl rec asks os-snap for the recorder (gpu-screen-recorder when installed, else wf-recorder; a gpu-screen-recorder that cannot start falls back to wf-recorder once), runs each segment through os-snap --rec-exec (the pid is still the recorder's, so the state file, pause, stop, the recording dot and the toast work as before), floats os-snap's recording control and sends a notification with the thumbnail when the shell is not running; without the shell a picked region opens in os-snap too. Hyprland rules float the editor, pin a pinned shot on every workspace and put the recording control at the top right. os-snap joins every build and deploy list (dev.ps1, remote-restart.sh, build-image.sh, build-shell-linux.sh, PKGBUILD); satty leaves the image and the package's dependencies)
      if (Test-Path "$rel\$b") { & $Scp @Opts "$rel\$b" "cnr@${HostName}:/tmp/$b.new" }
    }
    # The OS's scripts, root helpers, app entries and polkit actions (remote-restart.sh installs them
    # under /usr first, then links the old /usr/local/{bin,sbin} names to them; see its header).
    $usrTar = Join-Path $env:TEMP 'os-usr.tar'
    tar -cf $usrTar -C "$Hereootfs" usr/bin usr/lib/os/bin usr/share/applications usr/share/mime usr/share/polkit-1
    & $Scp @Opts $usrTar "cnr@${HostName}:/tmp/os-usr.tar"
    Remove-Item $usrTar
    & $Scp @Opts "$Here\rootfs\etc\os\hypr\hyprland.lua" "cnr@${HostName}:/tmp/hyprland.lua.new"
    & $Scp @Opts "$Here\rootfs\etc\os\hypr\binds.lua" "cnr@${HostName}:/tmp/binds.lua.new"
    Send-RemoteScript 'remote-migrate-prefix.sh'
    Invoke-RemoteScript 'remote-restart.sh'
  }
  default { throw "Unknown action: $Action (status | ssh | deploy)" }
}
