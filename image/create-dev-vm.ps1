# Creates the Hyper-V development VM. Run once in an ADMINISTRATOR PowerShell.
#   - Adds the user to the "Hyper-V Administrators" group (so later steps can run without admin;
#     you must sign out and back in for it to take effect).
#   - Clears the sparse flag on os-dev.vhdx (Hyper-V does not accept sparse VHDX).
#   - Creates a Gen 2 VM: 4 CPUs, 8 GB RAM, Secure Boot off, Default Switch.
$ErrorActionPreference = 'Stop'
$VmName = 'os-dev'
$Vhdx   = 'C:\Users\Cnr\WSL\vm\os-dev.vhdx'

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'Run this script as Administrator (PowerShell > right-click > Run as administrator).' -ForegroundColor Red
    exit 1
}

# Hyper-V Administrators (by SID S-1-5-32-578, because the group name differs on localized Windows)
$me = "$env:USERDOMAIN\$env:USERNAME"
try {
    Add-LocalGroupMember -SID 'S-1-5-32-578' -Member $me -ErrorAction Stop
    Write-Host "$me was added to the Hyper-V Administrators group (takes effect after signing out and back in)."
} catch {
    Write-Host "Group membership: $($_.Exception.Message)"
}

if (-not (Test-Path $Vhdx)) { throw "VHDX not found: $Vhdx" }
fsutil sparse setflag $Vhdx 0 | Out-Null

if (Get-VM -Name $VmName -ErrorAction SilentlyContinue) {
    Write-Host "$VmName already exists; updating disk."
    Stop-VM -Name $VmName -TurnOff -Force -ErrorAction SilentlyContinue
} else {
    New-VM -Name $VmName -Generation 2 -MemoryStartupBytes 8GB -VHDPath $Vhdx -SwitchName 'Default Switch' | Out-Null
    Set-VMProcessor -VMName $VmName -Count 4
    Set-VMMemory -VMName $VmName -DynamicMemoryEnabled $false
    Set-VMFirmware -VMName $VmName -EnableSecureBoot Off
    Set-VM -Name $VmName -AutomaticCheckpointsEnabled $false
    Enable-VMIntegrationService -VMName $VmName -Name 'Guest Service Interface' -ErrorAction SilentlyContinue
    Write-Host "$VmName created."
}

Start-VM -Name $VmName
Start-Process vmconnect.exe -ArgumentList 'localhost', $VmName
Write-Host 'VM started. The IP address shows up within a few minutes:'
Start-Sleep -Seconds 60
(Get-VMNetworkAdapter -VMName $VmName).IPAddresses
