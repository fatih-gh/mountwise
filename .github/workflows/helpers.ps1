
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
if (-not ('Win.User32' -as [type])) {
    Add-Type -Namespace Win -Name User32 -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr hwnd);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int data, IntPtr extra);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT r);
'@
}

function Wait-Until([scriptblock]$Condition, [int]$Seconds, [string]$What) {
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 500
    }
    Save-Shot 'timeout'
    if ($dir -and (Test-Path (Join-Path $dir 'data\Mountwise.log'))) {
        Write-Output '--- end of Mountwise.log ---'
        Get-Content (Join-Path $dir 'data\Mountwise.log') -Tail 40 | Write-Output
    }
    throw "Timed out after $Seconds s waiting for $What"
}

function Find-MainWindow($Process) {
    $desk = [System.Windows.Automation.AutomationElement]::RootElement
    $c = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $Process.Id)
    foreach ($w in $desk.FindAll([System.Windows.Automation.TreeScope]::Children, $c)) {
        $name = $w.Current.Name
        if ($name -like 'Mountwise*' -and $name -ne 'Mountwise tray' -and $w.Current.ClassName -ne 'NativeWindowsGuiWindow') {
            return [IntPtr]$w.Current.NativeWindowHandle
        }
    }
    [IntPtr]::Zero
}

function Wait-MainWindow($Process) {
    $script:hwnd = [IntPtr]::Zero
    Wait-Until { $script:hwnd = Find-MainWindow $Process; $script:hwnd -ne [IntPtr]::Zero } 30 'the main window'
    return $script:hwnd
}

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

function Get-UiWindows([IntPtr]$Window) {
    $list = @()
    try { $list += [System.Windows.Automation.AutomationElement]::FromHandle($Window) } catch { }
    $desk = [System.Windows.Automation.AutomationElement]::RootElement
    foreach ($id in (Get-Process Mountwise -ErrorAction SilentlyContinue).Id) {
        $c = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $id)
        foreach ($w in $desk.FindAll([System.Windows.Automation.TreeScope]::Children, $c)) {
            if ($w.Current.NativeWindowHandle -ne $Window.ToInt64()) { $list += $w }
        }
    }
    $list
}

function Invoke-UiButton([IntPtr]$Window, [string]$Name) {
    $cond = New-Object System.Windows.Automation.AndCondition(
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)),
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty, $true)))
    $el = $null
    $until = (Get-Date).AddSeconds(15)
    while (-not $el -and (Get-Date) -lt $until) {
        foreach ($w in (Get-UiWindows $Window)) {
            try { $el = $w.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond) } catch { $el = $null }
            if ($el) {
                if ($w.Current.NativeWindowHandle -ne $Window.ToInt64()) {
                    Write-Output ("Found '{0}' in window 0x{1:x} '{2}' instead of 0x{3:x}" -f $Name, $w.Current.NativeWindowHandle, $w.Current.Name, $Window.ToInt64())
                }
                break
            }
        }
        if (-not $el) { Start-Sleep -Milliseconds 500 }
    }
    if (-not $el) {
        Save-Shot 'missing-ui-element'
        foreach ($w in (Get-UiWindows $Window)) {
            try {
                $all = $w.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
                Write-Output ("Window 0x{0:x} '{1}' class '{2}' offscreen {3}: {4} elements" -f $w.Current.NativeWindowHandle, $w.Current.Name, $w.Current.ClassName, $w.Current.IsOffscreen, $all.Count)
                foreach ($e in $all) { Write-Output ("  {0} '{1}'" -f $e.Current.ControlType.ProgrammaticName, $e.Current.Name) }
            } catch { Write-Output "Window gone: $_" }
        }
        throw "UI element '$Name' not found"
    }
    $el.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Invoke-UiToggle([IntPtr]$Window, [string]$Name) {
    $cond = New-Object System.Windows.Automation.AndCondition(
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)),
        (New-Object System.Windows.Automation.OrCondition(
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty, $true)),
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty, $true)))))
    $el = $null
    $until = (Get-Date).AddSeconds(15)
    while (-not $el -and (Get-Date) -lt $until) {
        foreach ($w in (Get-UiWindows $Window)) {
            try { $el = $w.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond) } catch { $el = $null }
            if ($el) { break }
        }
        if (-not $el) { Start-Sleep -Milliseconds 500 }
    }
    if (-not $el) { Save-Shot 'missing-ui-element'; throw "UI element '$Name' not found" }
    $p = $null
    if ($el.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { return $p.Toggle() }
    if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { return $p.Invoke() }
    throw "UI element '$Name' can't be toggled"
}

function Set-UiText([IntPtr]$Window, [string]$Name, [string]$Text) {
    $cond = New-Object System.Windows.Automation.AndCondition(
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)),
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::IsValuePatternAvailableProperty, $true)))
    $el = $null
    $until = (Get-Date).AddSeconds(15)
    while (-not $el -and (Get-Date) -lt $until) {
        foreach ($w in (Get-UiWindows $Window)) {
            try { $el = $w.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond) } catch { $el = $null }
            if ($el) { break }
        }
        if (-not $el) { Start-Sleep -Milliseconds 500 }
    }
    if (-not $el) { Save-Shot 'missing-ui-element'; throw "Text field '$Name' not found" }
    $el.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
    Start-Sleep -Milliseconds 300
}

function Use-FileDialog([string]$Title, [string]$Path) {
    $h = [IntPtr]::Zero
    $until = (Get-Date).AddSeconds(20)
    while ($h -eq [IntPtr]::Zero -and (Get-Date) -lt $until) {
        $h = [Win.User32]::FindWindowExW([IntPtr]::Zero, [IntPtr]::Zero, '#32770', $Title)
        if ($h -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 500 }
    }
    if ($h -eq [IntPtr]::Zero) { Save-Shot 'timeout'; throw "Timed out waiting for the '$Title' window" }
    Start-Sleep -Seconds 1
    $dlg = [System.Windows.Automation.AutomationElement]::FromHandle($h)
    $edit = $null
    foreach ($id in '1001', '1148') {
        $c = New-Object System.Windows.Automation.AndCondition(
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::AutomationIdProperty, $id)),
            (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)))
        $edit = $dlg.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $c)
        if ($edit) { break }
    }
    if (-not $edit) { Save-Shot 'file-dialog'; throw "No file name box in '$Title'" }
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Path)
    Start-Sleep -Milliseconds 500
    $okCond = New-Object System.Windows.Automation.AndCondition(
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::AutomationIdProperty, '1')),
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty, $true)))
    $ok = $dlg.FindFirst([System.Windows.Automation.TreeScope]::Children, $okCond)
    if (-not $ok) { $ok = $dlg.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $okCond) }
    if (-not $ok) { Save-Shot 'file-dialog'; throw "No default button in '$Title'" }
    $ok.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Wait-Until { [Win.User32]::FindWindowExW([IntPtr]::Zero, [IntPtr]::Zero, '#32770', $Title) -eq [IntPtr]::Zero } 20 "the '$Title' window to close"
}

function Invoke-Rc([string]$Dir, [string]$Method, [int]$Port = 5572) {
    $pass = (Get-Content -Raw (Join-Path $Dir 'data\rc-pass.txt')).Trim()
    $auth = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("mountwise:$pass"))
    Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/$Method" -Headers @{ Authorization = "Basic $auth" } -ContentType 'application/json' -Body '{}'
}

function Test-UiElement([IntPtr]$Window, [string]$Name) {
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    foreach ($w in (Get-UiWindows $Window)) {
        try { if ($w.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)) { return $true } } catch { }
    }
    $false
}

function Show-UiElement([IntPtr]$Window, [string]$Name) {
    if (Test-UiElement $Window $Name) { return }
    Focus-Window $Window
    $r = New-Object Win.User32+RECT
    [void][Win.User32]::GetWindowRect($Window, [ref]$r)
    [void][Win.User32]::SetCursorPos([int](($r.Left + $r.Right) / 2), [int](($r.Top + $r.Bottom) / 2))
    $cx = [int](($r.Right - $r.Left) / 2)
    $cy = [int](($r.Bottom - $r.Top) / 2)
    $sx = [int](($r.Left + $r.Right) / 2)
    $sy = [int](($r.Top + $r.Bottom) / 2)
    $wheel = [IntPtr]([long](([uint32]((-240) -band 0xFFFF)) -shl 16))
    foreach ($i in 1..30) {
        [void][Win.User32]::PostMessageW($Window, 0x0200, [IntPtr]::Zero, [IntPtr](($cy -shl 16) -bor $cx))
        [void][Win.User32]::PostMessageW($Window, 0x020A, $wheel, [IntPtr](($sy -shl 16) -bor ($sx -band 0xFFFF)))
        if ($i % 2 -eq 0) { [Win.User32]::mouse_event(0x0800, 0, 0, -240, [IntPtr]::Zero) }
        Start-Sleep -Milliseconds 300
        if (Test-UiElement $Window $Name) { return }
    }
    Save-Shot 'missing-ui-element'
    throw "UI element '$Name' did not scroll into view"
}

function Focus-Window([IntPtr]$Window) {
    [void][Win.User32]::SetForegroundWindow($Window)
    Start-Sleep -Milliseconds 500
}

function Find-Window([string]$Title) {
    [Win.User32]::FindWindowExW([IntPtr]::Zero, [IntPtr]::Zero, [NullString]::Value, $Title)
}

function Test-Flyout {
    $h = Find-Window 'Mountwise tray'
    $h -ne [IntPtr]::Zero -and [Win.User32]::IsWindowVisible($h)
}

function Click-Button([IntPtr]$Window, [string]$Text) {
    $btn = [Win.User32]::FindWindowExW($Window, [IntPtr]::Zero, 'Button', $Text)
    if ($btn -eq [IntPtr]::Zero) { throw "Button '$Text' not found" }
    $id = [Win.User32]::GetDlgCtrlID($btn)
    [void][Win.User32]::PostMessageW($Window, 0x0111, [IntPtr]$id, $btn)  # WM_COMMAND, BN_CLICKED
}

function Get-Dialogs {
    $list = @()
    $h = [IntPtr]::Zero
    while ($true) {
        $h = [Win.User32]::FindWindowExW([IntPtr]::Zero, $h, '#32770', 'Mountwise')
        if ($h -eq [IntPtr]::Zero) { return , $list }
        if ([Win.User32]::IsWindowVisible($h)) { $list += $h }
    }
}

function Find-DialogButton([IntPtr]$Dialog, [int]$Id) {
    $btn = [IntPtr]::Zero
    while ($true) {
        $btn = [Win.User32]::FindWindowExW($Dialog, $btn, 'Button', [NullString]::Value)
        if ($btn -eq [IntPtr]::Zero -or [Win.User32]::GetDlgCtrlID($btn) -eq $Id) { return $btn }
    }
}

function Find-Dialog {
    $all = Get-Dialogs
    if ($all.Count -eq 0) { return [IntPtr]::Zero }
    $all[0]
}

function Answer-Dialog([int]$Button) {
    Start-Sleep -Milliseconds 300
    $all = Get-Dialogs
    if ($all.Count -eq 0) { throw 'No dialog to answer' }
    $dlg = $all | Where-Object { (Find-DialogButton $_ $Button) -ne [IntPtr]::Zero } | Select-Object -First 1
    if (-not $dlg) { $dlg = $all[0] }
    foreach ($i in 1..20) {
        $btn = Find-DialogButton $dlg $Button
        if ($btn -ne [IntPtr]::Zero) {
            [void][Win.User32]::PostMessageW($btn, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
        }
        [void][Win.User32]::PostMessageW($dlg, 0x0111, [IntPtr]$Button, $btn)
        Start-Sleep -Milliseconds 500
        if (-not [Win.User32]::IsWindowVisible($dlg)) { return }
        if ($i -ge 4) {
            $name = @{ 1 = 'OK'; 6 = 'Yes'; 7 = 'No'; 2 = 'Cancel' }[$Button]
            try {
                $el = [System.Windows.Automation.AutomationElement]::FromHandle($dlg)
                $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
                $b = $el.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
                if ($b) { $b.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
            } catch { }
        }
    }
    foreach ($d in $all) {
        $ids = @()
        $b = [IntPtr]::Zero
        while (($b = [Win.User32]::FindWindowExW($d, $b, [NullString]::Value, [NullString]::Value)) -ne [IntPtr]::Zero) { $ids += [Win.User32]::GetDlgCtrlID($b) }
        Write-Output "Dialog $d children: $($ids -join ',')"
    }
    Save-Shot 'dialog-not-closed'
    throw 'The dialog did not close'
}

function Test-Dialog {
    (Find-Dialog) -ne [IntPtr]::Zero
}

function Save-Shot([string]$Name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $file = Join-Path $env:RUNNER_TEMP "$Name.png"
    $bmp.Save($file)
    $b64 = [Convert]::ToBase64String([IO.File]::ReadAllBytes($file))
    Write-Output "##SHOT $Name##"
    for ($i = 0; $i -lt $b64.Length; $i += 4000) { Write-Output $b64.Substring($i, [Math]::Min(4000, $b64.Length - $i)) }
    Write-Output '##END##'
}

function Get-OutsideState {
    @(
        "$env:LOCALAPPDATA\Mountwise",
        "$env:LOCALAPPDATA\Programs\Mountwise",
        "$env:LOCALAPPDATA\rclone",
        "$env:APPDATA\rclone",
        "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Mountwise.lnk",
        "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Startup\Mountwise.lnk"
    ) | ForEach-Object { [pscustomobject]@{ Path = $_; Exists = (Test-Path $_) } }
}

function Assert-NothingOutside($Before) {
    foreach ($b in $Before) {
        if (-not $b.Exists -and (Test-Path $b.Path)) { throw "The portable copy wrote outside its folder: $($b.Path)" }
    }
    Write-Output 'Nothing was written outside the portable folder'
}

function Assert-NoCrash([string]$Dir) {
    $log = Get-Content -Raw (Join-Path $Dir 'data\Mountwise.log')
    if ($log -match 'CRASH') { throw "The app logged a crash:`n$log" }
}
