<#
.SYNOPSIS
    Presses a button in a browser's own dialog through UI Automation, for the end-to-end check.

.DESCRIPTION
    A page cannot press the browser's own dialogs, and DevTools cannot reach them: the
    permission dialog that the extension's "Allow on all sites" opens is one. This script looks
    only at the top-level windows of the process -ProcessId (the browser the check started),
    finds a button named -Name in them, and invokes it with the Invoke pattern, the way a screen
    reader would. It sends no keystrokes and moves no mouse. Chromium ignores a press on a dialog
    that has only just appeared (it guards against click-jacking), so the button is pressed
    -SettleMilliseconds after it was first seen. Exit 0 once pressed, 1 when no such button
    appeared within -Seconds.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\live\press-button.ps1 -ProcessId 1234 -Name Allow
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][int]$ProcessId,
    [Parameter(Mandatory)][string]$Name,
    [int]$Seconds = 10,
    [int]$SettleMilliseconds = 1500
)

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$automation = [System.Windows.Automation.AutomationElement]
$root = $automation::RootElement
$inProcess = New-Object System.Windows.Automation.PropertyCondition ($automation::ProcessIdProperty), $ProcessId
$isButton = New-Object System.Windows.Automation.PropertyCondition ($automation::ControlTypeProperty), ([System.Windows.Automation.ControlType]::Button)
$deadline = (Get-Date).AddSeconds($Seconds)
while ((Get-Date) -lt $deadline) {
    foreach ($window in $root.FindAll([System.Windows.Automation.TreeScope]::Children, $inProcess)) {
        $button = @($window.FindAll([System.Windows.Automation.TreeScope]::Descendants, $isButton) |
                Where-Object { $_.Current.Name -eq $Name }) | Select-Object -First 1
        if ($button) {
            Start-Sleep -Milliseconds $SettleMilliseconds
            $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
            Write-Output "pressed '$Name' in '$($window.Current.Name)'"
            exit 0
        }
    }
    Start-Sleep -Milliseconds 250
}
Write-Output "no button named '$Name' appeared in the windows of process $ProcessId within $Seconds s"
exit 1
