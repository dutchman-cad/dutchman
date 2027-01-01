# UI Automation helpers for test-windows-msi.ps1. Run on an interactive Windows desktop.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type -ReferencedAssemblies @([System.Windows.Automation.AutomationElement].Assembly.Location,
    [System.Windows.Automation.AutomationProperty].Assembly.Location,
    'System.Threading.Thread.dll', 'System.Threading.dll') @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Automation;
public static class InstallerPicture {
    private static string error;
    public static string Error { get { return Volatile.Read(ref error); } }
    public static void Invoke(AutomationElement control) {
        // Some MSI controls block Invoke until the next modal dialog closes.
        // Keep the driver free to observe and capture the progress page.
        var worker = new Thread(() => {
            try { ((InvokePattern)control.GetCurrentPattern(InvokePattern.Pattern)).Invoke(); }
            catch (Exception e) { Volatile.Write(ref error, e.Message); }
        });
        worker.IsBackground = true;
        worker.Start();
    }
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
}
'@
$pages = Join-Path (Resolve-Path dist).Path 'installer-pages'
New-Item -ItemType Directory -Force $pages | Out-Null

function Find-InstallerWindow {
    # MSI may host its dialogs in a different msiexec process, so match the product's title
    # and Windows Installer's own window classes (MsiDialogCloseClass, MsiDialogNoCloseClass),
    # rather than assuming the launcher's process owns them.
    $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll(
        [System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($window in $windows) {
        if ($window.Current.Name -like 'Dutchman Convert*' -and
            ($window.Current.ClassName -like 'MsiDialog*' -or $window.Current.ClassName -eq '#32770')) { return $window }
    }
    return $null
}
function Find-InstallerControl($Window, [string]$Name) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    return $Window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}
function Wait-InstallerControl([string]$Name, [int]$Seconds = 30) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    do {
        if ([InstallerPicture]::Error) { throw "Installer UI action failed: $([InstallerPicture]::Error)" }
        $window = Find-InstallerWindow
        if ($window) {
            $control = Find-InstallerControl $window $Name
            if ($control -and !$control.Current.IsOffscreen) { return $control }
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "The installer did not show '$Name' within $Seconds seconds"
}
function Invoke-InstallerButton([string]$Name) {
    $control = Wait-InstallerControl $Name
    Assert-True $control.Current.IsEnabled "The installer button '$Name' is disabled"
    [InstallerPicture]::Invoke($control)
}
function Set-InstallerCheckbox([string]$Name, [bool]$Checked) {
    $control = Wait-InstallerControl $Name
    $toggle = $control.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    $on = [System.Windows.Automation.ToggleState]::On
    if (($toggle.Current.ToggleState -eq $on) -ne $Checked) { $toggle.Toggle() }
    Assert-True (($toggle.Current.ToggleState -eq $on) -eq $Checked) "Could not set '$Name'"
}
function Save-InstallerPage([string]$Name) {
    $window = Find-InstallerWindow
    Assert-True ($null -ne $window) "No installer window for $Name"
    Save-Window $window $Name
}
function Save-AppWindow($App, [string]$Name) {
    # A user who just pressed Finish has to see something: the app, or a message box that says
    # why it can't open (a build machine may have no usable graphics driver).
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $App.Id)
    $find = {
        $found = [System.Windows.Automation.AutomationElement]::RootElement.FindFirst(
            [System.Windows.Automation.TreeScope]::Children, $condition)
        if ($found -and $found.Current.BoundingRectangle.Width -gt 0) { $found }
    }
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    $window = $null
    do {
        Assert-True (!$App.HasExited) 'The app closed right after Finish without showing anything'
        # A window that only flashes up is not one a user can read, so look again after a while.
        if (& $find) { Start-Sleep -Seconds 3; $window = & $find }
        if ($window) { break }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $deadline)
    Assert-True ($null -ne $window) 'The app showed no lasting window within 60 seconds of Finish'
    Write-Host "The app's first window: '$($window.Current.Name)'"
    Save-Window $window $Name
}
function Save-Window($window, [string]$Name) {
    $rect = $window.Current.BoundingRectangle
    Assert-True ($rect.Width -gt 0 -and $rect.Height -gt 0) "No visible installer page for $Name"
    $picture = [Drawing.Bitmap]::new([int]$rect.Width, [int]$rect.Height,
        [Drawing.Imaging.PixelFormat]::Format24bppRgb)
    try {
        $graphics = [Drawing.Graphics]::FromImage($picture)
        try {
            $dc = $graphics.GetHdc()
            try {
                $drawn = [InstallerPicture]::PrintWindow([IntPtr]$window.Current.NativeWindowHandle, $dc, 2)
            } finally { $graphics.ReleaseHdc($dc) }
            Assert-True $drawn "Could not capture the installer page $Name"
        } finally { $graphics.Dispose() }
        $picture.Save((Join-Path $pages "$Name.png"), [Drawing.Imaging.ImageFormat]::Png)
    } finally { $picture.Dispose() }
}
function Write-InstallerWindows {
    # Name what was on the screen, so a failed walk can be read from the log.
    $all = [System.Windows.Automation.Condition]::TrueCondition
    foreach ($window in [System.Windows.Automation.AutomationElement]::RootElement.FindAll(
            [System.Windows.Automation.TreeScope]::Children, $all)) {
        Write-Host "WINDOW '$($window.Current.Name)' class $($window.Current.ClassName)"
        if ($window.Current.Name -notlike 'Dutchman*') { continue }
        foreach ($control in $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, $all)) {
            Write-Host "  $($control.Current.ControlType.ProgrammaticName) '$($control.Current.Name)' enabled $($control.Current.IsEnabled)"
        }
    }
}
function Run-InstallerPages([bool]$Launch) {
    $label = if ($Launch) { 'open' } else { 'closed' }
    Assert-True (@(Get-Process -Name dutchman-gui -ErrorAction SilentlyContinue).Count -eq 0) 'Dutchman is already running before the wizard'
    $logPath = Join-Path (Resolve-Path dist).Path "msi-pages-$label.log"
    $process = Start-Process "$env:SystemRoot\System32\msiexec.exe" -PassThru `
        -ArgumentList "/i `"$msi`" /norestart /L*v `"$logPath`""
    $launched = $null
    try {
        $null = Wait-InstallerControl 'Next'
        Save-InstallerPage "$label-01-welcome"
        Invoke-InstallerButton 'Next'
        $null = Wait-InstallerControl 'I accept the terms in the License Agreement'
        Save-InstallerPage "$label-02-license"
        # Walk Back and Next before accepting the license.
        Invoke-InstallerButton 'Back'
        $null = Wait-InstallerControl 'Dutchman Convert converts CAD designs into SolidCraft designs and installs for you only, without administrator rights.'
        Invoke-InstallerButton 'Next'
        Set-InstallerCheckbox 'I accept the terms in the License Agreement' $true
        Invoke-InstallerButton 'Next'
        $desktopControl = Wait-InstallerControl 'Add a shortcut to the desktop'
        $toggle = $desktopControl.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
        Assert-True ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) 'The desktop shortcut must start unchecked'
        Set-InstallerCheckbox 'Add a shortcut to the desktop' $Launch
        Save-InstallerPage "$label-03-options"
        Invoke-InstallerButton 'Back'
        $null = Wait-InstallerControl 'I accept the terms in the License Agreement'
        Invoke-InstallerButton 'Next'
        $desktopControl = Wait-InstallerControl 'Add a shortcut to the desktop'
        $toggle = $desktopControl.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
        Assert-True (($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) -eq $Launch) 'Back and Next changed the desktop shortcut choice'
        Invoke-InstallerButton 'Install'
        # The progress dialog stays up through file copying and registration. Capture
        # it as soon as the options page closes, before waiting for the finish page.
        $null = Wait-InstallerControl 'Status:' 60
        Save-InstallerPage "$label-04-progress"
        $finishCheckbox = Wait-InstallerControl 'Open Dutchman now' 180
        $toggle = $finishCheckbox.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
        Assert-True ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) 'Open Dutchman now must start checked'
        Set-InstallerCheckbox 'Open Dutchman now' $Launch
        Save-InstallerPage "$label-05-finish"
        Invoke-InstallerButton 'Finish'
        Wait-MsiProcess $process -NoGui:(!$Launch)
        Assert-True ($process.ExitCode -eq 0) "Wizard install failed with $($process.ExitCode)"
        if ($Launch) {
            $deadline = [DateTime]::UtcNow.AddSeconds(30)
            do {
                $launched = Get-Process -Name dutchman-gui -ErrorAction SilentlyContinue |
                    Where-Object { $_.Path -ieq (Join-Path $install 'dutchman-gui.exe') } | Select-Object -First 1
                if ($launched) { break }
                Start-Sleep -Milliseconds 100
            } while ([DateTime]::UtcNow -lt $deadline)
            Assert-True ($null -ne $launched) 'Finish did not open the installed Dutchman app'
            # Open the handle while the app runs, so its end can still be seen afterwards.
            $null = $launched.Handle
            Save-AppWindow $launched "$label-06-app"
        } else {
            Assert-NoDutchman
            # Keep observing after msiexec exits to catch a detached launch.
            $deadline = [DateTime]::UtcNow.AddSeconds(3)
            do { Assert-NoDutchman; Start-Sleep -Milliseconds 100 } while ([DateTime]::UtcNow -lt $deadline)
        }
        Check-Installed $Version
        Assert-True ((Test-Path $desktopShortcut) -eq $Launch) 'The wizard did not follow the desktop shortcut choice'
    } catch {
        $failure = $_
        Write-InstallerWindows
        try { Save-InstallerPage "$label-failure" }
        catch { Write-Warning "Could not save the failed installer page: $_" }
        throw $failure
    } finally {
        if (!$process.HasExited) { Stop-Process -Id $process.Id -ErrorAction SilentlyContinue }
        if ($Launch -and !$launched) {
            $launched = Get-Process -Name dutchman-gui -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -ieq (Join-Path $install 'dutchman-gui.exe') } | Select-Object -First 1
        }
        if ($launched) {
            Stop-Process -Id $launched.Id -ErrorAction SilentlyContinue
            Assert-True ($launched.WaitForExit(10000)) 'The launched Dutchman app did not stop'
        }
    }
    Run-Msi '/x' $msi "msi-pages-$label-uninstall.log"
    Check-Clean
}

Run-InstallerPages $false
Run-InstallerPages $true
