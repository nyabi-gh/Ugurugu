# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Nyabi (nyabi-gh)

<#
.SYNOPSIS
GUI checks of 3.0 that need a real window, run inside Windows Sandbox.

.DESCRIPTION
Started at logon by the .wsb that prepare.ps1 -Scenario gui writes, with
C:\ugu\in (ugurugu.exe; read-only) and C:\ugu\out (results and screenshots)
mapped. Keys and the mouse go to the front window, so this runs only in the
Sandbox, where the app is the only window. Checks: the notice about an
unexpected close, the exe and window icons, the help window, turning and
flipping the view, the eyedropper's cursor, the docks of a short window,
the splits and menu bar of a small window,
the save dialog's added extension, the transform box's cursors, no blank
frame when pressing during playback, a tab keeping its drawing while
another is shown, every tab coming back after a crash, Tab moving the
keyboard focus, a file opened from outside going to the open window as
a tab, the window opening where and as it closed, pixel art GIFs
enlarged into blocks and the pixel size of new pixel art, the
navigator moving the view, Shift and a press joining the last stroke,
Alt and a right-drag sizing the brush, a locked layer refusing edits
and staying locked through a save, and a brush tip registered from the
layer, turned, renamed and deleted.
"Screen set" photographs every panel, menu and dialog in Korean and English
for reviewing the look, and "Screen set at 100%" in Korean, English and
Japanese with the interface drawn at 100%; the names they press come from
the .ftl files.
in\only.txt, from prepare.ps1 -Only, limits the run to the steps it names.
The screenshots are of the Sandbox's screen.
Runs in Windows PowerShell 5.1.
#>

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$title = 'GUI checks'
$in = 'C:\ugu\in'
$out = 'C:\ugu\out'
$installRoot = $in
$logs = Join-Path $out 'logs'
$app = Join-Path $in 'ugurugu.exe'
$results = New-Object System.Collections.ArrayList
# Names of the steps to run, one a line; all without the file.
$onlyFile = Join-Path $in 'only.txt'
$only = if (Test-Path $onlyFile) { @(Get-Content $onlyFile | Where-Object { $_ }) } else { @() }

. (Join-Path $PSScriptRoot 'common.ps1')
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class Native
{
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct CURSORINFO { public int cbSize, flags; public IntPtr hCursor; public POINT pt; }

    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorInfo(ref CURSORINFO info);
    [DllImport("user32.dll")] public static extern IntPtr LoadCursor(IntPtr instance, IntPtr name);
    [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, int dx, int dy, int data, UIntPtr extra);

    public static void Front(IntPtr hwnd)
    {
        keybd_event(0x12, 0, 0, UIntPtr.Zero);
        keybd_event(0x12, 0, 2, UIntPtr.Zero);
        SetForegroundWindow(hwnd);
    }

    public static void MoveTo(int x, int y)
    {
        SetCursorPos(x, y);
        mouse_event(0x1, 1, 0, 0, UIntPtr.Zero);
        mouse_event(0x1, -1, 0, 0, UIntPtr.Zero);
    }

    public static void Wheel(int notches)
    {
        mouse_event(0x800, 0, 0, notches * 120, UIntPtr.Zero);
    }

    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);

    // An absolute move, as a real mouse sends it.
    public static void Glide(int x, int y)
    {
        int dx = (int)((x * 65535L) / (GetSystemMetrics(0) - 1));
        int dy = (int)((y * 65535L) / (GetSystemMetrics(1) - 1));
        mouse_event(0x8001, dx, dy, 0, UIntPtr.Zero);
    }

    public static void Down() { mouse_event(0x2, 0, 0, 0, UIntPtr.Zero); }
    public static void Up() { mouse_event(0x4, 0, 0, 0, UIntPtr.Zero); }
    public static void RightDown() { mouse_event(0x8, 0, 0, 0, UIntPtr.Zero); }
    public static void RightUp() { mouse_event(0x10, 0, 0, 0, UIntPtr.Zero); }
    // A key held across mouse input, which SendKeys cannot do.
    public static void KeyDown(byte key) { keybd_event(key, 0, 0, UIntPtr.Zero); }
    public static void KeyUp(byte key) { keybd_event(key, 0, 2, UIntPtr.Zero); }
    public static void RightClick()
    {
        mouse_event(0x8, 0, 0, 0, UIntPtr.Zero);
        mouse_event(0x10, 0, 0, 0, UIntPtr.Zero);
    }

    // A drag through the points, in steps of a few pixels every few ms.
    public static void Drag(int[] xs, int[] ys, int stride = 4)
    {
        Glide(xs[0], ys[0]);
        System.Threading.Thread.Sleep(50);
        Down();
        for (int i = 1; i < xs.Length; i++)
        {
            int steps = Math.Max(1, (int)(Math.Sqrt(Math.Pow(xs[i] - xs[i - 1], 2) + Math.Pow(ys[i] - ys[i - 1], 2)) / stride));
            for (int s = 1; s <= steps; s++)
            {
                Glide(xs[i - 1] + (xs[i] - xs[i - 1]) * s / steps, ys[i - 1] + (ys[i] - ys[i - 1]) * s / steps);
                System.Threading.Thread.Sleep(4);
            }
        }
        System.Threading.Thread.Sleep(50);
        Up();
    }

    // Pixels in the screen rectangle whose channels average under `limit`,
    // as fast as the screen can be read.
    static int Dark(System.Drawing.Bitmap bitmap, System.Drawing.Graphics graphics, int x, int y, int limit = 96)
    {
        graphics.CopyFromScreen(x, y, 0, 0, bitmap.Size);
        var area = new System.Drawing.Rectangle(0, 0, bitmap.Width, bitmap.Height);
        var data = bitmap.LockBits(area, System.Drawing.Imaging.ImageLockMode.ReadOnly, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
        var bytes = new byte[data.Stride * data.Height];
        Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
        bitmap.UnlockBits(data);
        int dark = 0;
        for (int i = 0; i < bytes.Length; i += 4)
            if (bytes[i] + bytes[i + 1] + bytes[i + 2] < 3 * limit) dark++;
        return dark;
    }

    // Drags from (x0, y0) to (x1, y1) in `moves` moves about 1 ms apart, as
    // a 1000 Hz mouse reports, holds, and returns the ms from the last move
    // until the rectangle shows dark pixels, or -1 after `timeoutMs`.
    public static long DragAndWait(int x0, int y0, int x1, int y1, int moves, int x, int y, int w, int h, int timeoutMs, int limit = 96)
    {
        var bitmap = new System.Drawing.Bitmap(w, h, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
        var graphics = System.Drawing.Graphics.FromImage(bitmap);
        Glide(x0, y0);
        System.Threading.Thread.Sleep(50);
        Down();
        var tick = System.Diagnostics.Stopwatch.StartNew();
        for (int i = 1; i <= moves; i++)
        {
            Glide(x0 + (x1 - x0) * i / moves, y0 + (y1 - y0) * i / moves);
            while (tick.Elapsed.TotalMilliseconds < i) { }
        }
        var clock = System.Diagnostics.Stopwatch.StartNew();
        long shown = -1;
        while (clock.ElapsedMilliseconds < timeoutMs)
        {
            if (Dark(bitmap, graphics, x, y, limit) > 0)
            {
                shown = clock.ElapsedMilliseconds;
                break;
            }
        }
        System.Threading.Thread.Sleep(100);
        Up();
        graphics.Dispose();
        bitmap.Dispose();
        return shown;
    }

    public static int DarkIn(int x, int y, int w, int h, int limit = 96)
    {
        using (var bitmap = new System.Drawing.Bitmap(w, h, System.Drawing.Imaging.PixelFormat.Format32bppArgb))
        using (var graphics = System.Drawing.Graphics.FromImage(bitmap))
            return Dark(bitmap, graphics, x, y, limit);
    }

    // Counts of dark pixels in the rectangle while playing: before, then
    // after pressing at (px, py) and holding for the given time.
    public static string PressAndWatch(int px, int py, int x, int y, int w, int h, int before, int holdMs)
    {
        var bitmap = new System.Drawing.Bitmap(w, h, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
        var graphics = System.Drawing.Graphics.FromImage(bitmap);
        var counts = new System.Collections.Generic.List<string>();
        for (int i = 0; i < before; i++) counts.Add(Dark(bitmap, graphics, x, y).ToString());
        counts.Add("|");
        Glide(px, py);
        System.Threading.Thread.Sleep(30);
        var clock = System.Diagnostics.Stopwatch.StartNew();
        Down();
        while (clock.ElapsedMilliseconds < holdMs)
            counts.Add(Dark(bitmap, graphics, x, y).ToString());
        Up();
        graphics.Dispose();
        bitmap.Dispose();
        return string.Join(" ", counts);
    }

    public static bool CursorIs(int id)
    {
        var info = new CURSORINFO();
        info.cbSize = Marshal.SizeOf(typeof(CURSORINFO));
        GetCursorInfo(ref info);
        return info.hCursor == LoadCursor(IntPtr.Zero, new IntPtr(id));
    }

    delegate bool EnumProc(IntPtr hwnd, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, System.Text.StringBuilder text, int count);

    // A visible dialog-class top-level window of the process, or zero.
    public static IntPtr Dialog(uint process)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, data) =>
        {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            var kind = new System.Text.StringBuilder(64);
            GetClassName(hwnd, kind, 64);
            if (owner == process && IsWindowVisible(hwnd) && kind.ToString() == "#32770")
            {
                found = hwnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static string CursorName()
    {
        var info = new CURSORINFO();
        info.cbSize = Marshal.SizeOf(typeof(CURSORINFO));
        GetCursorInfo(ref info);
        int[] ids = { 32512, 32513, 32515, 32646, 32642, 32643, 32644, 32645, 32649 };
        string[] names = { "arrow", "ibeam", "cross", "sizeall", "sizenwse", "sizenesw", "sizewe", "sizens", "hand" };
        for (int i = 0; i < ids.Length; i++)
            if (info.hCursor == LoadCursor(IntPtr.Zero, new IntPtr(ids[i]))) return names[i];
        return "custom 0x" + info.hCursor.ToString("x");
    }
}
'@

[void][Native]::SetProcessDpiAwarenessContext([IntPtr](-4))
$script:shots = 0

function Stop-Apps {
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
}

function Get-FreeMegabytes {
    [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1KB)
}

# CPU seconds each process has used so far, by id and name.
function Get-ProcessSeconds {
    $seconds = @{}
    foreach ($process in Get-Process) {
        if ($null -ne $process.CPU) {
            $seconds["$($process.Id) $($process.ProcessName)"] = $process.CPU
        }
    }
    $seconds
}

# The five processes that used the most CPU between two Get-ProcessSeconds.
function Get-Busiest($Before, $After) {
    $used = foreach ($key in $After.Keys) {
        $from = if ($Before.ContainsKey($key)) { $Before[$key] } else { 0 }
        [pscustomobject]@{ Name = ($key -split ' ', 2)[1]; Seconds = $After[$key] - $from }
    }
    ($used | Sort-Object Seconds -Descending | Select-Object -First 5 |
        ForEach-Object { '{0} {1:0.0}' -f $_.Name, $_.Seconds }) -join ', '
}

function Save-Screen([string] $Name) {
    $script:shots++
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
    $file = Join-Path $out ("{0:00}-$Name.png" -f $script:shots)
    $bitmap.Save($file)
    $graphics.Dispose()
    $bitmap.Dispose()
    Split-Path -Leaf $file
}

# The interface's words in $Language, by key, from its .ftl file.
function Read-Words([string] $Language) {
    $words = @{}
    foreach ($line in [IO.File]::ReadAllLines((Join-Path $in "$Language.ftl"), [Text.Encoding]::UTF8)) {
        if ($line -match '^([a-z0-9-]+) = (.*)$') {
            $words[$Matches[1]] = $Matches[2]
        }
    }
    $words
}

function Start-App([int] $Width = 1600, [int] $Height = 1000, [string] $Language = 'en') {
    $env:UGURUGU_LANGUAGE = $Language
    $env:UGURUGU_SETTINGS_PATH = Join-Path $env:TEMP 'gui-settings.json'
    $env:UGURUGU_RECOVERY_PATH = Join-Path $env:TEMP 'gui-recovery'
    $env:UGURUGU_LOG_PATH = $logs
    if (-not (Test-Path $env:UGURUGU_SETTINGS_PATH)) {
        Set-Content -Path $env:UGURUGU_SETTINGS_PATH -Encoding ascii -Value '{"format": "ugurugu.settings", "version": 1, "checkForUpdates": false}'
    }
    Start-Process -FilePath $app | Out-Null
    $process = Wait-Window
    # Without a place of its own the window opens maximized on a screen too
    # small for 1600 x 1000, as the Sandbox's is; restored first, it takes the
    # size given.
    [void][Native]::ShowWindow($process.MainWindowHandle, 9)
    [void][Native]::SetWindowPos($process.MainWindowHandle, [IntPtr]::Zero, 50, 50, $Width, $Height, 4)
    [Native]::Front($process.MainWindowHandle)
    # Read when the window is ready, by its name in $Language.
    [void](Get-Value $process (Read-Words $Language)['canvas-zoom-percent'])
    Start-Sleep -Seconds 1
    $process
}

function Get-Rect($Process) {
    $rect = New-Object Native+RECT
    [void][Native]::GetWindowRect($Process.MainWindowHandle, [ref]$rect)
    $rect
}

function Format-Rect($Rect) {
    "$($Rect.Left),$($Rect.Top),$($Rect.Right),$($Rect.Bottom)"
}

# Labels and tooltips share names with controls, so the first element with
# a usable pattern is taken.
function Find-Pattern($Process, [string] $Name, $Patterns, [switch] $Prefix) {
    Wait-Until {
        $root = [Windows.Automation.AutomationElement]::FromHandle($Process.MainWindowHandle)
        $all = $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
        foreach ($element in $all) {
            $label = [string]$element.Current.Name
            if (-not ($label -eq $Name -or ($Prefix -and $label.StartsWith($Name)))) {
                continue
            }
            foreach ($pattern in $Patterns) {
                $found = $null
                if ($element.TryGetCurrentPattern($pattern, [ref]$found)) {
                    return , $found
                }
            }
        }
    } 15 "a control named '$Name'"
}

function Invoke-Named($Process, [string] $Name, [switch] $Prefix) {
    $pattern = Find-Pattern $Process $Name @([Windows.Automation.InvokePattern]::Pattern,
        [Windows.Automation.TogglePattern]::Pattern, [Windows.Automation.SelectionItemPattern]::Pattern) -Prefix:$Prefix
    if ($pattern -is [Windows.Automation.InvokePattern]) {
        $pattern.Invoke()
    } elseif ($pattern -is [Windows.Automation.TogglePattern]) {
        $pattern.Toggle()
    } else {
        $pattern.Select()
    }
    Start-Sleep -Milliseconds 500
}

# Types $Text into the field named $Name and presses Enter.
function Set-Field($Process, [string] $Name, [string] $Text) {
    $element = Wait-Until {
        $root = [Windows.Automation.AutomationElement]::FromHandle($Process.MainWindowHandle)
        $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, $Name)
        foreach ($found in $root.FindAll([Windows.Automation.TreeScope]::Descendants, $match)) {
            $pattern = $null
            if ($found.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
                return , $found
            }
        }
    } 15 "a field named '$Name'"
    $box = $element.Current.BoundingRectangle
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    [Native]::Down()
    [Native]::Up()
    Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('^a')
    [Windows.Forms.SendKeys]::SendWait($Text)
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 500
}

function Get-Value($Process, [string] $Name) {
    $pattern = Find-Pattern $Process $Name @([Windows.Automation.RangeValuePattern]::Pattern,
        [Windows.Automation.ValuePattern]::Pattern)
    if ($pattern -is [Windows.Automation.ValuePattern]) {
        return [double]($pattern.Current.Value -replace '[^0-9.\-]', '')
    }
    [double]$pattern.Current.Value
}

# The document's edges on the screen: from the middle of the window along a
# row and a column until the colour changes. Run on an empty document.
function Find-Paper($Process, [switch] $Below) {
    $rect = Get-Rect $Process
    [Native]::MoveTo($rect.Right - 5, $rect.Bottom - 5)
    Start-Sleep -Milliseconds 300
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
    $cx = [int](($rect.Left + $rect.Right) / 2)
    $cy = [int](($rect.Top + $rect.Bottom) / 2)
    # -Below: the first white below the middle, for a document a bar over
    # the canvas has pushed down.
    if ($Below) {
        $white = { param($y) $c = $bitmap.GetPixel($cx, $y); $c.R -gt 235 -and $c.G -gt 235 -and $c.B -gt 235 }
        while ($cy -lt $rect.Bottom - 1 -and -not (& $white $cy)) { $cy++ }
        # Past the frame's handles along its top edge.
        $cy += 40
    }
    $paper = $bitmap.GetPixel($cx, $cy)
    $same = {
        param($x, $y)
        $c = $bitmap.GetPixel($x, $y)
        [Math]::Abs($c.R - $paper.R) + [Math]::Abs($c.G - $paper.G) + [Math]::Abs($c.B - $paper.B) -lt 30
    }
    $left = $cx; while ($left -gt $rect.Left -and (& $same ($left - 1) $cy)) { $left-- }
    $right = $cx; while ($right -lt $rect.Right -and (& $same ($right + 1) $cy)) { $right++ }
    $top = $cy; while ($top -gt $rect.Top -and (& $same $cx ($top - 1))) { $top-- }
    $bottom = $cy; while ($bottom -lt $rect.Bottom -and (& $same $cx ($bottom + 1))) { $bottom++ }
    $graphics.Dispose()
    $bitmap.Dispose()
    if ($right - $left -lt 200 -or $bottom - $top -lt 200) {
        throw "No document found in the middle of the window ($left, $top, $right, $bottom); $(Save-Screen 'no-document')"
    }
    [pscustomobject]@{ Left = $left; Top = $top; Right = $right; Bottom = $bottom; Colour = "$($paper.R),$($paper.G),$($paper.B)" }
}

# Frames whose dark pixels fall to under half of the fewest while playing,
# or cover over half the area, are a flash.
function Test-Flash([string] $Counts, [int] $Area) {
    $before, $after = $Counts -split ' \| '
    $base = @($before -split ' ' | ForEach-Object { [int]$_ })
    $seen = @($after -split ' ' | ForEach-Object { [int]$_ })
    $low = ($base | Measure-Object -Minimum).Minimum
    $flashes = @($seen | Where-Object { $_ -lt $low / 2 -or $_ -gt $Area / 2 })
    [pscustomobject]@{ Low = $low; Frames = $seen.Count; Flashes = $flashes.Count; Counts = $Counts }
}

# Whether an element named $Name is there now.
function Test-Named($Process, [string] $Name) {
    Start-Sleep -Milliseconds 500
    $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, $Name)
    Read-Automation {
        $root = [Windows.Automation.AutomationElement]::FromHandle($Process.MainWindowHandle)
        $null -ne $root.FindFirst([Windows.Automation.TreeScope]::Descendants, $match)
    } 15 "whether '$Name' is there"
}

function Send-Keys($Process, [string] $Keys) {
    [Native]::Front($Process.MainWindowHandle)
    Start-Sleep -Milliseconds 200
    [Windows.Forms.SendKeys]::SendWait($Keys)
    Start-Sleep -Milliseconds 500
}

# A Windows window (rgnupdt.exe) opens a few seconds after logon and takes
# the front.
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline -and -not (Get-Process rgnupdt -ErrorAction SilentlyContinue)) {
    Start-Sleep -Milliseconds 500
}
Get-Process rgnupdt -ErrorAction SilentlyContinue | Stop-Process -Force

Step 'Notice about an unexpected close' {
    New-Item -ItemType Directory -Force -Path $logs | Out-Null
    $record = Join-Path $logs 'crash-ugurugu-20261012-000000-1-panic-0.txt'
    Set-Content -Path $record -Encoding ascii -Value 'planted by gui.ps1'
    $process = Start-App
    [void](Find-Element $process { param($n) $n -eq 'Ugurugu closed unexpectedly' } 20 'the notice')
    $shot = Save-Screen 'crash-notice'
    Press $process 'Close'
    Start-Sleep -Seconds 1
    $seen = Test-Path ($record -replace '\.txt$', '.seen.txt')
    Close-App $process
    if (-not $seen) {
        throw "The record was not marked as told about; $shot"
    }
    "notice shown and closed, record marked seen; $shot"
}

Step 'Exe and window icons' {
    $icon = [Drawing.Icon]::ExtractAssociatedIcon($app)
    $bitmap = $icon.ToBitmap()
    $file = Join-Path $out 'exe-icon.png'
    $bitmap.Save($file)
    $process = Start-App
    $shot = Save-Screen 'window-and-taskbar-icon'
    Close-App $process
    "exe icon $($bitmap.Width)x$($bitmap.Height) in exe-icon.png; title bar and taskbar in $shot"
}

# At 100% so the buttons under the layer list are on the screen.
Step 'Layer buttons' {
    $env:UGURUGU_UI_SCALE = '100'
    try {
        $process = Start-App
        Invoke-Named $process 'Add layer'
        $added = Test-Named $process 'Layer 2'
        Invoke-Named $process 'More layer commands'
        Invoke-Named $process 'Duplicate layer'
        $copied = (Test-Named $process 'Layer 2 copy') -and (Test-Named $process 'Layer 2')
        $shot = Save-Screen 'layer-buttons'
        Invoke-Named $process 'Merge with layer below'
        $merged = -not (Test-Named $process 'Layer 2 copy') -and (Test-Named $process 'Layer 2')
        Invoke-Named $process 'Delete layer'
        $deleted = -not (Test-Named $process 'Layer 2') -and (Test-Named $process 'Layer 1')
    } finally {
        Remove-Item Env:UGURUGU_UI_SCALE
        # The edits leave a project to save or restore.
        Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    }
    if (-not ($added -and $copied -and $merged -and $deleted)) {
        throw "added $added, copied $copied, merged $merged, deleted $deleted; $shot"
    }
    "added, duplicated through More layer commands, merged down and deleted by name; $shot"
}

Step 'Help window' {
    $process = Start-App
    Send-Keys $process '{F1}'
    [void](Find-Element $process { param($n) $n -eq 'Ugurugu Help' -or $n -eq 'Getting started' } 15 'the help window')
    $shot = Save-Screen 'help-window'
    Close-App $process
    "F1 opened it; $shot"
}

Step 'Turn and flip the view' {
    $process = Start-App
    $turn0 = Get-Value $process 'Canvas rotation angle'
    Invoke-Named $process 'Rotate canvas right'
    $turn1 = Get-Value $process 'Canvas rotation angle'
    Invoke-Named $process 'Flip canvas horizontally'
    $shot = Save-Screen 'turned-and-flipped'
    Invoke-Named $process 'Reset canvas rotation'
    $turn2 = Get-Value $process 'Canvas rotation angle'
    Close-App $process
    if ($turn1 - $turn0 -ne 5 -or $turn2 -ne 0) {
        throw "turn $turn0 -> $turn1 -> $turn2; $shot"
    }
    "turn $turn0 -> $turn1 (right) -> $turn2 (reset); flipped in $shot"
}

Step 'Eyedropper cursor' {
    $process = Start-App
    $rect = Get-Rect $process
    Invoke-Named $process 'Eyedropper'
    [Native]::MoveTo([int](($rect.Left + $rect.Right) / 2), [int](($rect.Top + $rect.Bottom) / 2))
    Start-Sleep -Milliseconds 500
    [Native]::MoveTo([int](($rect.Left + $rect.Right) / 2) + 10, [int](($rect.Top + $rect.Bottom) / 2))
    Start-Sleep -Milliseconds 500
    $cursor = [Native]::CursorName()
    $shot = Save-Screen 'eyedropper-cursor'
    Close-App $process
    if ($cursor -ne 'cross') {
        throw "cursor over the canvas: $cursor; $shot"
    }
    "cursor over the canvas: $cursor"
}

Step 'Docks of a short window' {
    $process = Start-App 1000 520
    $rect = Get-Rect $process
    $before = Save-Screen 'short-window'
    [Native]::MoveTo($rect.Left + 250, $rect.Top + 300)
    Start-Sleep -Milliseconds 300
    [Native]::Wheel(-10)
    Start-Sleep -Milliseconds 800
    $after = Save-Screen 'short-window-left-dock-scrolled'
    [Native]::MoveTo($rect.Right - 150, $rect.Top + 300)
    Start-Sleep -Milliseconds 300
    [Native]::Wheel(-10)
    Start-Sleep -Milliseconds 800
    $right = Save-Screen 'short-window-right-dock-scrolled'
    Close-App $process
    "window 1000x520; $before, $after, $right"
}

# The small-window layout: the first window maximized on a screen that does
# not hold 1600 x 1000 points with room to spare, the splits between dock groups dragged with the mouse
# and moved with Up and Down, an open list keeping the arrows, and Panels,
# Undo and Redo at the menu bar's right end.
Step 'Splits and the menu bar of a small window' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $words = Read-Words 'en'
    $env:UGURUGU_LANGUAGE = 'en'
    $env:UGURUGU_SETTINGS_PATH = Join-Path $env:TEMP 'gui-settings.json'
    $env:UGURUGU_RECOVERY_PATH = Join-Path $env:TEMP 'gui-recovery'
    $env:UGURUGU_LOG_PATH = $logs
    Set-Content -Path $env:UGURUGU_SETTINGS_PATH -Encoding ascii -Value '{"format": "ugurugu.settings", "version": 1, "checkForUpdates": false}'
    Start-Process -FilePath $app | Out-Null
    $process = Wait-Window
    [void](Get-Value $process $words['canvas-zoom-percent'])
    Start-Sleep -Seconds 1
    $scale = [Native]::GetDpiForWindow($process.MainWindowHandle) / 96.0
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    # As the app's first_place: 1600 x 1000 within 90% by 80% of the screen.
    $small = $screen.Width / $scale * 0.9 -lt 1600 -or $screen.Height / $scale * 0.8 -lt 1000
    $maximized = [Native]::IsZoomed($process.MainWindowHandle)
    $first = Save-Screen 'small-first-window'
    Close-App $process

    $process = Start-App 1600 1000
    $rect = Get-Rect $process
    $middle = ($rect.Left + $rect.Right) / 2
    # The Panels button is named by its tip.
    $ends = @('panels-tip', 'edit-undo', 'edit-redo') | ForEach-Object {
        $name = $words[$_]
        $element = Find-Element $process { param($n) $n -eq $name } 15 "'$name'"
        [pscustomobject]@{ Name = $name; X = [int]$element.Current.BoundingRectangle.X }
    }
    $left = @($ends | Where-Object { $_.X -lt $middle })

    $prefix = $words['dock-height'].Substring(0, $words['dock-height'].IndexOf('{'))
    $split = Find-Element $process { param($n) $n.StartsWith($prefix) } 15 'a split'
    $name = $split.Current.Name
    $height = { $split.GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern).Current.Value }
    $box = $split.Current.BoundingRectangle
    $x = [int]($box.X + $box.Width / 2)
    $y = [int]($box.Y + $box.Height / 2)
    $start = & $height
    [Native]::Glide($x, $y)
    Start-Sleep -Milliseconds 500
    $cursor = [Native]::CursorName()
    [Native]::Drag(@($x, $x), @($y, ($y + 60)))
    Start-Sleep -Milliseconds 500
    $split = Find-Element $process { param($n) $n -eq $name } 15 "'$name'"
    $dragged = & $height
    $shot = Save-Screen 'small-split-dragged'
    $split.SetFocus()
    Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('{DOWN}')
    Start-Sleep -Milliseconds 500
    $split = Find-Element $process { param($n) $n -eq $name } 15 "'$name'"
    $keyed = & $height

    $blend = Find-Element $process { param($n) $n -eq $words['blend-mode-name'] } 15 'the blend mode list'
    $box = $blend.Current.BoundingRectangle
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    [Native]::Down()
    [Native]::Up()
    Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait('{DOWN}')
    Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('{DOWN}')
    Start-Sleep -Milliseconds 500
    $focused = [string][Windows.Automation.AutomationElement]::FocusedElement.Current.Name
    $listed = Save-Screen 'small-open-list-arrows'
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 500
    $split = Find-Element $process { param($n) $n -eq $name } 15 "'$name'"
    $after = & $height
    Close-App $process

    $ends = ($ends | ForEach-Object { "$($_.Name) at $($_.X)" }) -join ', '
    $detail = "screen $($screen.Width)x$($screen.Height) at $($scale * 100)%, first window maximized: $maximized ($first); " +
        "$ends (window middle $middle); '$name' $start -> dragged 60 px $dragged -> Down $keyed, cursor $cursor ($shot); " +
        "Down twice in the open list: focus on '$focused', split $after ($listed)"
    $drag = $dragged - $start
    if ($maximized -ne $small -or $left -or $cursor -ne 'sizens' -or [Math]::Abs($drag - 60 / $scale) -gt 2 -or
        $keyed - $dragged -ne 16 -or $after -ne $keyed -or $focused.StartsWith($prefix)) {
        throw $detail
    }
    $detail
}

Step 'Save dialog with another extension typed' {
    $documents = [Environment]::GetFolderPath('MyDocuments')
    $existing = Join-Path $documents 'probe.png.ugurugu'
    Set-Content -Path $existing -Encoding ascii -Value 'keep'
    $process = Start-App
    Invoke-Named $process 'File'
    [void](Save-Screen 'file-menu')
    Invoke-Named $process 'Save as' -Prefix
    Start-Sleep -Seconds 1
    [void](Save-Screen 'save-as-pressed')
    $owner = [uint32]$process.Id
    # The first file dialog of a new Sandbox has taken over 20 s.
    $dialog = Wait-Until { $found = [Native]::Dialog($owner); if ($found -ne [IntPtr]::Zero) { $found } } 90 'the save dialog'
    $dialogName = Read-Automation { [Windows.Automation.AutomationElement]::FromHandle($dialog).Current.Name } 15 "the save dialog's name"
    Start-Sleep -Seconds 2
    [Native]::Front($dialog)
    Start-Sleep -Milliseconds 500
    # The first keys can arrive before the name box has the focus.
    [Windows.Forms.SendKeys]::SendWait('^a')
    Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait('probe.png')
    Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Seconds 2
    $shot = Save-Screen 'after-typing-probe-png'
    $next = [Native]::Dialog($owner)
    $open = if ($next -ne [IntPtr]::Zero) {
        Read-Automation { [Windows.Automation.AutomationElement]::FromHandle($next).Current.Name } 15 "the next dialog's name"
    } else {
        'none'
    }
    for ($i = 0; $i -lt 3 -and [Native]::Dialog($owner) -ne [IntPtr]::Zero; $i++) {
        [Native]::Front([Native]::Dialog($owner))
        [Windows.Forms.SendKeys]::SendWait('{ESC}')
        Start-Sleep -Milliseconds 800
    }
    $kept = (Get-Content $existing -Raw).Trim()
    $files = @(Get-ChildItem $documents -Filter '*.ugurugu' | ForEach-Object Name)
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    if ($kept -ne 'keep') {
        throw "probe.png.ugurugu was replaced without asking; files: $($files -join ', '); $shot"
    }
    "dialog '$dialogName'; after 'probe.png': dialog then '$open'; probe.png.ugurugu kept; files: $($files -join ', '); $shot"
}

Step 'Transform box cursors' {
    # A forced close before leaves a project to restore.
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Send-Keys $process 'b'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.3)), ($paper.Left + [int]($w * 0.45))),
        @(($paper.Top + [int]($h * 0.3)), ($paper.Top + [int]($h * 0.4))))
    Send-Keys $process '^a'
    Send-Keys $process '^t'
    Start-Sleep -Milliseconds 500
    $mx = [int](($paper.Left + $paper.Right) / 2)
    $my = [int](($paper.Top + $paper.Bottom) / 2)
    $spots = [ordered]@{
        'top left' = @($paper.Left, $paper.Top, 'sizenwse')
        'top right' = @($paper.Right, $paper.Top, 'sizenesw')
        'bottom right' = @($paper.Right, $paper.Bottom, 'sizenwse')
        'bottom left' = @($paper.Left, $paper.Bottom, 'sizenesw')
        'top' = @($mx, $paper.Top, 'sizens')
        'right' = @($paper.Right, $my, 'sizewe')
        'bottom' = @($mx, $paper.Bottom, 'sizens')
        'left' = @($paper.Left, $my, 'sizewe')
        'inside' = @(($mx + 40), ($my + 40), 'sizeall')
        'outside (turn)' = @(($paper.Left - 30), ($paper.Top - 30), 'arrow')
    }
    $seen = @()
    $wrong = @()
    foreach ($spot in $spots.GetEnumerator()) {
        [Native]::MoveTo($spot.Value[0], $spot.Value[1])
        Start-Sleep -Milliseconds 300
        [Native]::MoveTo($spot.Value[0] + 1, $spot.Value[1])
        Start-Sleep -Milliseconds 300
        $cursor = [Native]::CursorName()
        $seen += "$($spot.Key) $cursor"
        if ($cursor -ne $spot.Value[2]) {
            $wrong += "$($spot.Key): $cursor, not $($spot.Value[2])"
        }
    }
    [Native]::MoveTo($paper.Right, $paper.Bottom)
    Start-Sleep -Milliseconds 300
    $shot = Save-Screen 'transform-box'
    Send-Keys $process '{ESC}'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    if ($wrong) {
        throw "$($wrong -join ', '); $shot"
    }
    "document $($paper.Left),$($paper.Top)-$($paper.Right),$($paper.Bottom); $($seen -join ', '); $shot"
}

Step 'Pressing during playback keeps the frame shown' {
    # A forced close before leaves a project to restore.
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    $x = $paper.Left + [int]($w * 0.3)
    $y = $paper.Top + [int]($h * 0.3)
    $rw = [int]($w * 0.4)
    $rh = [int]($h * 0.4)
    Send-Keys $process 'b'
    $xs = @(); $ys = @()
    for ($i = 0; $i -le 8; $i++) {
        $xs += $x + 10 + [int](($rw - 20) * $i / 8)
        $ys += if ($i % 2) { $y + $rh - 10 } else { $y + 10 }
    }
    [Native]::Drag($xs, $ys)
    for ($i = 0; $i -le 8; $i++) {
        $xs[$i] = $x + 10 + [int](($rw - 20) * (8 - $i) / 8) + 7
    }
    [Native]::Drag($xs, $ys)
    $press = @(($paper.Left + [int]($w * 0.1)), ($paper.Top + [int]($h * 0.1)))
    $lines = @()
    $flashed = @()
    foreach ($tool in @(@('pen', 'b', 0), @('wand', 'w', 60))) {
        Send-Keys $process $tool[1]
        [Native]::MoveTo($paper.Right - 5, $paper.Bottom - 5)
        # Playing on after the pen's press, it is stopped for the wand.
        if ($tool[0] -eq 'wand') {
            Send-Keys $process 'p'
            Start-Sleep -Milliseconds 500
        }
        Send-Keys $process 'p'
        Start-Sleep -Milliseconds 1500
        $counts = [Native]::PressAndWatch($press[0] + $tool[2], $press[1], $x, $y, $rw, $rh, 30, 1000)
        $flash = Test-Flash $counts ($rw * $rh)
        if ($flash.Low -lt 100) {
            throw "Too little drawn to watch: $counts"
        }
        # Playback goes on once the stroke or the click is over.
        Start-Sleep -Milliseconds 300
        $frame = Get-Value $process 'Current frame'
        Start-Sleep -Milliseconds 1000
        $later = Get-Value $process 'Current frame'
        $lines += "$($tool[0]): $($flash.Frames) frames after the press, $($flash.Flashes) flashed (fewest dark while playing $($flash.Low)), frame after release $frame -> $later 1 s later: $counts"
        if ($flash.Flashes) {
            $flashed += $tool[0]
        }
        if ($frame -eq $later) {
            $flashed += "$($tool[0]) (playback did not go on)"
        }
        Start-Sleep -Seconds 1
    }
    $shot = Save-Screen 'after-pressing-during-playback'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    if ($flashed) {
        throw "flashed with $($flashed -join ', '); $($lines -join ' // '); $shot"
    }
    "$($lines -join ' // '); $shot"
}

# Issue #51: a large shape dragged with a fast mouse shows its last size
# soon after the pointer stops (evidence 58).
Step 'A bucket fill during playback plays on' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    # A closed box of pen strokes in the middle.
    $box = @(($paper.Left + [int]($w * 0.3)), ($paper.Top + [int]($h * 0.3)),
        ($paper.Left + [int]($w * 0.7)), ($paper.Top + [int]($h * 0.7)))
    Send-Keys $process 'b'
    [Native]::Drag(@($box[0], $box[2], $box[2], $box[0], $box[0]), @($box[1], $box[1], $box[3], $box[3], ($box[1] - 4)))
    Send-Keys $process 'g'
    [Native]::MoveTo($paper.Right - 5, $paper.Bottom - 5)
    Send-Keys $process 'p'
    Start-Sleep -Milliseconds 1500
    $before = Get-Value $process 'Current frame'
    Start-Sleep -Milliseconds 700
    $playing = (Get-Value $process 'Current frame') -ne $before
    # Click inside the box while it plays.
    [Native]::Drag(@([int](($box[0] + $box[2]) / 2), [int](($box[0] + $box[2]) / 2)), @([int](($box[1] + $box[3]) / 2), [int](($box[1] + $box[3]) / 2)))
    [Native]::MoveTo($paper.Right - 5, $paper.Bottom - 5)
    Start-Sleep -Milliseconds 300
    $frames = @()
    for ($i = 0; $i -lt 6; $i++) {
        $frames += Get-Value $process 'Current frame'
        Start-Sleep -Milliseconds 400
    }
    $shot = Save-Screen 'bucket-during-playback'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $moving = @($frames | Select-Object -Unique).Count -gt 1
    $detail = "playing before $playing; frames after the fill $($frames -join ', '); $shot"
    if (-not ($playing -and $moving)) {
        throw $detail
    }
    $detail
}

Step 'A dragged shape keeps up with the pointer' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Send-Keys $process 'u'
    Invoke-Named $process 'Ellipse'
    $x0 = $paper.Left + [int]($w * 0.05)
    $y0 = $paper.Top + [int]($h * 0.05)
    $x1 = $paper.Left + [int]($w * 0.95)
    $y1 = $paper.Top + [int]($h * 0.95)
    # The far right of the ellipse at its last size, which no smaller one reaches.
    $edge = @(($x1 - 6), ([int](($y0 + $y1) / 2) - 6), 12, 12)
    $before = [Native]::DarkIn($edge[0], $edge[1], $edge[2], $edge[3])
    $times = foreach ($run in 1..3) {
        $ms = [Native]::DragAndWait($x0, $y0, $x1, $y1, 1500, $edge[0], $edge[1], $edge[2], $edge[3], 5000)
        Send-Keys $process '^z'
        Start-Sleep -Milliseconds 500
        $ms
    }
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $detail = "paper $w x $h, dark before $before, last size shown after (ms): $($times -join ', ')"
    if ($before -gt 0 -or ($times | Where-Object { $_ -lt 0 -or $_ -gt 150 })) {
        throw $detail
    }
    $detail
}

# Issue #24: one round pixel pencil dot of 40 px at 100%, 75% and 300%, to
# compare with how another app shows its round pixel brush.
Step 'Round pixel dots at several zooms' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    Invoke-Named $process 'Edit'
    Invoke-Named $process 'Pixel mode'
    Start-Sleep -Milliseconds 500
    Send-Keys $process 'b'
    Invoke-Named $process 'Round Pixel Pencil'
    Set-Field $process 'Brush size' '40'
    $size = Get-Value $process 'Brush size'
    $words = Read-Words 'en'
    Set-Field $process $words['canvas-zoom-percent'] '100'
    $paper = Find-Paper $process
    $x = [int](($paper.Left + $paper.Right) / 2)
    $y = [int](($paper.Top + $paper.Bottom) / 2)
    [Native]::Drag(@($x, $x), @($y, $y))
    $shots = foreach ($zoom in 100, 75, 300) {
        Set-Field $process $words['canvas-zoom-percent'] "$zoom"
        $shown = Get-Value $process $words['canvas-zoom-percent']
        [Native]::MoveTo(5, 5)
        Start-Sleep -Milliseconds 300
        "$shown%: $(Save-Screen "round-dot-$zoom")"
    }
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    "brush size $size; $($shots -join '; ')"
}

Step 'Pixel mode from the Edit menu' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    Send-Keys $process 'b'
    $before = (Test-Named $process 'Ink Pen'), (Test-Named $process 'Pixel Pencil')
    Invoke-Named $process 'Edit'
    Invoke-Named $process 'Pixel mode'
    Start-Sleep -Milliseconds 500
    $on = (Test-Named $process 'Ink Pen'), (Test-Named $process 'Pixel Pencil')
    $tabs = Test-Named $process 'Airbrush'
    $shot = Save-Screen 'pixel-mode-brushes'
    Send-Keys $process 'g'
    $fillEdge = Test-Named $process 'Antialias fill edge'
    Send-Keys $process '^z'
    Send-Keys $process 'b'
    # The pixel pencil stays chosen, so its tab is shown; the tabs are back.
    $after = (Test-Named $process 'Airbrush'), (Test-Named $process 'Pixel Pencil')
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $detail = "before: ink $($before[0]), pixel $($before[1]); on: ink $($on[0]), pixel $($on[1]), tabs $tabs, fill edge choice $fillEdge; undone: tabs $($after[0]), pixel $($after[1]); $shot"
    if (-not $before[0] -or $on[0] -or -not $on[1] -or $tabs -or $fillEdge -or -not $after[0]) {
        throw $detail
    }
    $detail
}

Step 'Shapes and the round pixel pencil' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Send-Keys $process 'u'
    Invoke-Named $process 'Star'
    $points = Test-Named $process 'Points'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.1)), ($paper.Left + [int]($w * 0.3)), ($paper.Left + [int]($w * 0.45))),
        @(($paper.Top + [int]($h * 0.1)), ($paper.Top + [int]($h * 0.3)), ($paper.Top + [int]($h * 0.45))))
    $drawn = Test-Named $process 'Untitled*'
    Invoke-Named $process 'Polygon'
    $sides = Test-Named $process 'Sides'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.55)), ($paper.Left + [int]($w * 0.9))),
        @(($paper.Top + [int]($h * 0.1)), ($paper.Top + [int]($h * 0.45))))
    $shapes = Save-Screen 'shapes'
    Invoke-Named $process 'Edit'
    Invoke-Named $process 'Pixel mode'
    Start-Sleep -Milliseconds 500
    Send-Keys $process 'b'
    Invoke-Named $process 'Round Pixel Pencil'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.2)), ($paper.Left + [int]($w * 0.8))),
        @(($paper.Top + [int]($h * 0.75)), ($paper.Top + [int]($h * 0.8))))
    $round = Save-Screen 'round-pixel-pencil'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $detail = "star points control $points, drawn $drawn, polygon sides control $sides; $shapes; $round"
    if (-not ($points -and $drawn -and $sides)) {
        throw $detail
    }
    $detail
}

Step 'Filled shapes' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Send-Keys $process 'u'
    Invoke-Named $process 'Moon'
    Invoke-Named $process 'Both'
    $moon = @(($paper.Left + [int]($w * 0.05)), ($paper.Top + [int]($h * 0.1)), ($paper.Left + [int]($w * 0.45)), ($paper.Top + [int]($h * 0.9)))
    [Native]::Drag(@($moon[0], $moon[2]), @($moon[1], $moon[3]))
    Invoke-Named $process 'Trapezoid'
    Invoke-Named $process 'Fill'
    $trapezoid = @(($paper.Left + [int]($w * 0.55)), ($paper.Top + [int]($h * 0.2)), ($paper.Left + [int]($w * 0.95)), ($paper.Top + [int]($h * 0.8)))
    [Native]::Drag(@($trapezoid[0], $trapezoid[2]), @($trapezoid[1], $trapezoid[3]))
    Invoke-Named $process 'Star'
    $inner = Test-Named $process 'Inner corners'
    [Native]::MoveTo($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $shot = Save-Screen 'filled-shapes'
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
    $dark = {
        param($x, $y)
        $c = $bitmap.GetPixel([int]$x, [int]$y)
        $c.R + $c.G + $c.B -lt 200
    }
    # Inside the thick left part of the moon, its bite and the trapezoid's middle.
    $moonInside = & $dark ($moon[0] + ($moon[2] - $moon[0]) * 0.15) (($moon[1] + $moon[3]) / 2)
    $bite = & $dark ($moon[0] + ($moon[2] - $moon[0]) * 0.8) (($moon[1] + $moon[3]) / 2)
    $trapezoidInside = & $dark (($trapezoid[0] + $trapezoid[2]) / 2) (($trapezoid[1] + $trapezoid[3]) / 2)
    $graphics.Dispose()
    $bitmap.Dispose()
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $detail = "moon filled $moonInside, bite empty $(-not $bite), trapezoid filled $trapezoidInside, star inner control $inner; $shot"
    if (-not ($moonInside -and -not $bite -and $trapezoidInside -and $inner)) {
        throw $detail
    }
    $detail
}

# Presses the control whose name starts with the words for $Key, without a
# trailing ellipsis: menu items carry their shortcut after the label.
function Invoke-Word($Process, $Words, [string] $Key) {
    Invoke-Named $Process ($Words[$Key].TrimEnd([char]0x2026)) -Prefix
}

# Turns on Animation > Animation tools, which start off; the settings file a
# step before saved may have them on already.
function Enable-AnimationTools($Process, [string] $Language = 'en') {
    $words = Read-Words $Language
    Invoke-Word $Process $words 'menu-animation'
    $name = $words['view-animation-tools']
    $item = Find-Pattern $Process $name @([Windows.Automation.SelectionItemPattern]::Pattern,
        [Windows.Automation.TogglePattern]::Pattern)
    $on = if ($item -is [Windows.Automation.SelectionItemPattern]) { $item.Current.IsSelected }
        else { $item.Current.ToggleState -eq [Windows.Automation.ToggleState]::On }
    if ($on) {
        Send-Keys $Process '{ESC}'
    } else {
        Invoke-Named $Process $name
    }
}

# Draws a stroke across the middle of the document.
function Draw-Stroke($Process) {
    $paper = Find-Paper $Process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Send-Keys $Process 'b'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.2)), ($paper.Left + [int]($w * 0.5)), ($paper.Left + [int]($w * 0.8))),
        @(($paper.Top + [int]($h * 0.6)), ($paper.Top + [int]($h * 0.3)), ($paper.Top + [int]($h * 0.6))))
    $paper
}

# Where the dark pixels inside $Paper are on the screen now: their middle
# along x and how many, counting every second pixel each way; and how many
# pixels are reddish, as an onion skin's frames before.
function Get-Ink($Process, $Paper) {
    [Native]::MoveTo($Paper.Right + 40, $Paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
    $sum = 0; $count = 0; $red = 0
    for ($y = $Paper.Top + 2; $y -lt $Paper.Bottom - 2; $y += 2) {
        for ($x = $Paper.Left + 2; $x -lt $Paper.Right - 2; $x += 2) {
            $c = $bitmap.GetPixel($x, $y)
            if ($c.R + $c.G + $c.B -lt 200) { $sum += $x; $count++ }
            elseif ($c.R -gt $c.B + 25 -and $c.R -gt $c.G + 25) { $red++ }
        }
    }
    $graphics.Dispose()
    $bitmap.Dispose()
    $centre = if ($count) { [int]($sum / $count) } else { -1 }
    [pscustomobject]@{ Centre = $centre; Count = $count; Red = $red }
}

# Issue #157: Shift and a press draw on from where the last stroke lifted,
# with a guide while Shift is held; one undo takes the joined stroke away.
Step 'Shift and a press join the last stroke' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Send-Keys $process 'b'
    Set-Field $process 'Brush size' '8'
    $first = @(($paper.Left + [int]($w * 0.2)), ($paper.Top + [int]($h * 0.3)))
    $end = @(($paper.Left + [int]($w * 0.35)), ($paper.Top + [int]($h * 0.3)))
    $press = @(($paper.Left + [int]($w * 0.7)), ($paper.Top + [int]($h * 0.7)))
    $middle = @([int](($end[0] + $press[0]) / 2 - 6), [int](($end[1] + $press[1]) / 2 - 6), 12, 12)
    $firstMiddle = @([int](($first[0] + $end[0]) / 2 - 6), ($first[1] - 6), 12, 12)
    [Native]::Drag(@($first[0], $end[0]), @($first[1], $end[1]))
    Start-Sleep -Milliseconds 500
    [Native]::Glide($press[0], $press[1])
    Start-Sleep -Milliseconds 500
    $noShift = [Native]::DarkIn($middle[0], $middle[1], $middle[2], $middle[3])
    [Native]::KeyDown(0x10)
    Start-Sleep -Milliseconds 500
    $guide = [Native]::DarkIn($middle[0], $middle[1], $middle[2], $middle[3])
    $guideShot = Save-Screen 'shift-guide'
    [Native]::Down()
    Start-Sleep -Milliseconds 50
    [Native]::Up()
    [Native]::KeyUp(0x10)
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $line = [Native]::DarkIn($middle[0], $middle[1], $middle[2], $middle[3])
    $lineShot = Save-Screen 'shift-line'
    [Windows.Forms.SendKeys]::SendWait('^z')
    Start-Sleep -Milliseconds 700
    $undone = [Native]::DarkIn($middle[0], $middle[1], $middle[2], $middle[3])
    $kept = [Native]::DarkIn($firstMiddle[0], $firstMiddle[1], $firstMiddle[2], $firstMiddle[3])
    Stop-Apps
    $detail = "dark at the line's middle: without Shift $noShift, guide $guide, drawn $line, undone $undone; first stroke after undo $kept; $guideShot; $lineShot"
    if ($noShift -gt 0 -or $guide -eq 0 -or $line -eq 0 -or $undone -gt 0 -or $kept -eq 0) {
        throw $detail
    }
    $detail
}

# Whether the menu bar has the keyboard: Enter then opens the File menu.
# Closes what it opened.
function Test-MenuFocused($Process) {
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 500
    $words = Read-Words 'en'
    $item = $words['file-export-frame'].TrimEnd([char]0x2026)
    $open = Read-Automation {
        $root = [Windows.Automation.AutomationElement]::FromHandle($Process.MainWindowHandle)
        $all = $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
        @($all | Where-Object { ([string]$_.Current.Name).StartsWith($item) }).Count -gt 0
    } 15 'whether the File menu is open'
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 300
    $open
}

# Holds Alt and the right button at the middle of $Paper and drags right by
# $By; $Escape presses Esc before letting go, 'alt' with Alt still held and
# 'after-alt' once Alt is up. The brush size while held and after.
function Invoke-AltDrag($Process, $Paper, [int] $By, [string] $Escape = '') {
    $x = [int](($Paper.Left + $Paper.Right) / 2)
    $y = [int](($Paper.Top + $Paper.Bottom) / 2)
    $before = Get-Value $Process 'Brush size'
    [Native]::Glide($x, $y)
    Start-Sleep -Milliseconds 300
    [Native]::KeyDown(0x12)
    Start-Sleep -Milliseconds 100
    [Native]::RightDown()
    for ($i = 1; $i -le $By / 4; $i++) {
        [Native]::Glide($x + 4 * $i, $y)
        Start-Sleep -Milliseconds 8
    }
    Start-Sleep -Milliseconds 400
    $held = Get-Value $Process 'Brush size'
    $shot = Save-Screen "alt-drag-$By$Escape"
    if ($Escape -eq 'alt') {
        [Native]::KeyDown(0x1B); [Native]::KeyUp(0x1B)
        Start-Sleep -Milliseconds 300
    }
    [Native]::KeyUp(0x12)
    if ($Escape -eq 'after-alt') {
        Start-Sleep -Milliseconds 200
        [Native]::KeyDown(0x1B); [Native]::KeyUp(0x1B)
        Start-Sleep -Milliseconds 300
    }
    [Native]::RightUp()
    Start-Sleep -Milliseconds 500
    $foreground = [Native]::GetForegroundWindow() -eq $Process.MainWindowHandle
    [pscustomobject]@{ Before = $before; Held = $held; After = (Get-Value $Process 'Brush size'); Front = $foreground; Shot = $shot }
}

# Issue #157: Alt and a right-drag on the canvas size the brush, show the
# size by the ring, put it back on Esc, draw nothing, and letting go of Alt
# afterwards does not give the menu bar the keyboard as a lone Alt does.
Step 'Alt and a right-drag size the brush' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    Send-Keys $process 'b'
    Set-Field $process 'Brush size' '20'
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    $start = Get-Value $process 'Brush size'
    [Native]::KeyDown(0x12); [Native]::KeyUp(0x12)
    Start-Sleep -Milliseconds 300
    $loneAlt = Test-MenuFocused $process
    $grow = Invoke-AltDrag $process $paper 30
    $menu = Test-MenuFocused $process
    $drawn = Test-Named $process 'Untitled*'
    $escAfterAlt = Invoke-AltDrag $process $paper 30 'after-alt'
    $escWithAlt = Invoke-AltDrag $process $paper 30 'alt'
    $menuAfterEsc = Test-MenuFocused $process
    Stop-Apps
    $detail = "start $start; lone Alt focuses the menu $loneAlt; drag: held $($grow.Held), after $($grow.After), menu $menu, drawn $drawn, $($grow.Shot); " +
        "Esc after Alt: before $($escAfterAlt.Before), held $($escAfterAlt.Held), after $($escAfterAlt.After), $($escAfterAlt.Shot); " +
        "Esc with Alt: before $($escWithAlt.Before), held $($escWithAlt.Held), after $($escWithAlt.After), window in front $($escWithAlt.Front), menu $menuAfterEsc, $($escWithAlt.Shot)"
    # Esc with Alt held is only recorded: the Esc reached no window here
    # (docs/rust/evidence.md section 107).
    $failed = (-not $loneAlt) -or ($grow.Held -le $start) -or ($grow.After -ne $grow.Held) -or $menu -or $drawn -or
        ($escAfterAlt.Held -le $escAfterAlt.Before) -or ($escAfterAlt.After -ne $escAfterAlt.Before) -or
        (-not $escWithAlt.Front) -or $menuAfterEsc
    if ($failed) {
        throw $detail
    }
    $detail
}

# The navigator: a tab behind the wobble showing the whole canvas with a
# stroke in it; pressing on its picture brings that point to the middle of
# the view, and dragging the view's outline moves the view with it rather
# than jumping to where it was pressed.
Step 'Fade narrows a stroke and ends it' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $env:UGURUGU_LOG = 'info,wgpu_core=warn,wgpu_hal=warn,ugu_win=trace'
    $process = Start-App
    Remove-Item Env:UGURUGU_LOG
    $words = Read-Words 'en'
    Send-Keys $process 'b'
    Set-Field $process 'Brush size' '24'
    Set-Field $process $words['canvas-zoom-percent'] '100'
    Start-Sleep -Milliseconds 500
    $paper = Find-Paper $process
    $x = [Math]::Max($paper.Left + 20, 480)
    $y = $paper.Top + [int](($paper.Bottom - $paper.Top) / 2)
    $column = { param($At, $Line) [Native]::DarkIn($x + $At - 2, $Line - 30, 4, 60) }
    Set-Field $process $words['stroke-fade-name'] '300'
    Start-Sleep -Milliseconds 300
    # The Sandbox puts the pointer back where it was a move ago about twice
    # a second (docs/rust/evidence-log.md section 142). A stroke that went back
    # is longer than it looks, and its fade ends early, so the stroke is
    # read back as it was stored and drawn again until none got in. Drawn in
    # 13 moves, it takes less time than there is between two of them.
    $recovery = Join-Path $env:TEMP 'gui-recovery'
    $tries = 0
    do {
        $tries++
        $drawn = Get-Date
        [Native]::Drag(@($x, ($x + 416)), @($y, $y), 32)
        [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
        Start-Sleep -Milliseconds 700
        $start = & $column 30 $y
        $middle = & $column 160 $y
        $end = & $column 270 $y
        $past = & $column 340 $y
        $shot = Save-Screen 'fade-300'
        # The recovery copy is written once the document has been quiet.
        $stored = Wait-Until {
            Get-ChildItem -Recurse -Filter '*.ugurugu' $recovery -ErrorAction SilentlyContinue |
                Where-Object { $_.LastWriteTime -gt $drawn } | Select-Object -First 1
        } 20 'the recovery copy of the stroke'
        $stroke = (& (Join-Path $in 'ugu-doc.exe') strokes $stored.FullName | Select-Object -Last 1)
        if ($stroke -notmatch 'length ([0-9.]+) .* x ([0-9.]+)\.\.([0-9.]+) ') {
            throw "no stroke in the recovery copy: $stroke"
        }
        $extra = [double]$Matches[1] - ([double]$Matches[3] - [double]$Matches[2])
        if ($extra -gt 0.5) {
            Send-Keys $process '^z'
        }
    } while ($extra -gt 0.5 -and $tries -lt 10)
    if ($extra -gt 0.5) {
        throw "the pointer went back in each of $tries strokes, by $extra px in the last"
    }
    $line = $y - 90
    Set-Field $process $words['stroke-fade-name'] '0'
    Start-Sleep -Milliseconds 300
    [Native]::Drag(@($x, ($x + 600)), @($line, $line))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $whole = & $column 340 $line
    $wholeShot = Save-Screen 'fade-off'
    Stop-Apps
    $detail = "dark in a 4px column: at 30px $start, 160px $middle, 270px $end, 340px $past; without a fade at 340px $whole; stroke $tries had no move back; $shot; $wholeShot"
    if (-not ($start -gt $middle -and $middle -gt $end -and $end -gt 0 -and $past -eq 0 -and $whole -gt 0)) {
        throw $detail
    }
    $detail
}

# A layer's outline, turned on in its properties: a line drawn afterwards has
# the outline's colour beside it, and turning it off takes that away.
Step 'An outline goes around what a layer shows' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    # The default window scrolls the layer's properties out of reach.
    [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle).GetCurrentPattern(
        [Windows.Automation.WindowPattern]::Pattern).SetWindowVisualState(
        [Windows.Automation.WindowVisualState]::Maximized)
    Start-Sleep -Milliseconds 800
    $words = Read-Words 'en'
    Send-Keys $process 'b'
    Set-Field $process 'Brush size' '24'
    Set-Field $process $words['canvas-zoom-percent'] '100'
    Start-Sleep -Milliseconds 500
    $paper = Find-Paper $process
    $x = [Math]::Max($paper.Left + 40, 480)
    $y = $paper.Top + [int](($paper.Bottom - $paper.Top) / 2)
    $at = {
        param($PixelX, $PixelY)
        $bitmap = New-Object Drawing.Bitmap 1, 1
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($PixelX, $PixelY, 0, 0, (New-Object Drawing.Size 1, 1))
        $c = $bitmap.GetPixel(0, 0)
        $graphics.Dispose()
        $bitmap.Dispose()
        $c
    }
    $isRed = { param($c) $c.R -gt 200 -and $c.G -lt 90 -and $c.B -lt 90 }
    Invoke-Named $process $words['layer-outline']
    Set-Field $process $words['layer-outline-width'] '12'
    Start-Sleep -Milliseconds 500
    [Native]::Drag(@($x, ($x + 400)), @($y, $y))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 800
    $beside = & $at ($x + 200) ($y - 18)
    $inside = & $at ($x + 200) $y
    $far = & $at ($x + 200) ($y - 44)
    $shot = Save-Screen 'outline-on'
    Invoke-Named $process $words['layer-outline']
    Start-Sleep -Milliseconds 800
    $without = & $at ($x + 200) ($y - 18)
    $offShot = Save-Screen 'outline-off'
    Stop-Apps
    $detail = "18px above the line: $beside; on the line: $inside; 44px above: $far; outline off, 18px above: $without; $shot; $offShot"
    if (-not ((& $isRed $beside) -and -not (& $isRed $inside) -and -not (& $isRed $far) -and -not (& $isRed $without))) {
        throw $detail
    }
    $detail
}

# A locked layer refuses a stroke, the layer move tool and a merge into it,
# and stays locked through a save and an open.
Step 'A locked layer refuses edits and stays locked when saved' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    # Where the save dialog opens; a typed full path lost letters there.
    $document = Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'locked.ugurugu'
    Remove-Item -Force $document -ErrorAction SilentlyContinue
    $process = Start-App
    # The default window scrolls the layer's properties out of reach.
    [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle).GetCurrentPattern(
        [Windows.Automation.WindowPattern]::Pattern).SetWindowVisualState(
        [Windows.Automation.WindowVisualState]::Maximized)
    Start-Sleep -Milliseconds 800
    $words = Read-Words 'en'
    $paper = Draw-Stroke $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    $drawn = Get-Ink $process $paper
    Invoke-Named $process $words['layer-lock']
    $mark = Test-Named $process $words['layer-locked']
    $lockShot = Save-Screen 'lock-on'

    [Native]::Drag(@(($paper.Left + [int]($w * 0.2)), ($paper.Left + [int]($w * 0.8))),
        @(($paper.Top + [int]($h * 0.85)), ($paper.Top + [int]($h * 0.85))))
    $drawNotice = Test-Named $process $words['draw-layer-locked']
    $drawShot = Save-Screen 'lock-draw-notice'
    $afterDraw = Get-Ink $process $paper

    Enable-AnimationTools $process
    Invoke-Named $process $words['tool-move-rail']
    $moveTool = Save-Screen 'lock-move-tool'
    # The move tool's settings are off while the layer is locked.
    $fieldsOff = -not (Read-Automation {
        $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
        $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, $words['motion-x'])
        @($root.FindAll([Windows.Automation.TreeScope]::Descendants, $match) | Where-Object {
            $pattern = $null
            $_.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$pattern) -or
                $_.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)
        } | Where-Object { $_.Current.IsEnabled }).Count -gt 0
    } 15 'whether the X field is on')
    [Native]::Drag(@(($paper.Left + [int]($w * 0.5)), ($paper.Left + [int]($w * 0.7))),
        @(($paper.Top + [int]($h * 0.5)), ($paper.Top + [int]($h * 0.5))))
    $moveNotice = Test-Named $process $words['draw-layer-locked']
    $moveShot = Save-Screen 'lock-move-notice'
    $afterMove = Get-Ink $process $paper

    Invoke-Named $process $words['layer-add']
    $merge = Find-Element $process { param($n) $n -eq $words['layer-merge'] } 15 'the merge button'
    $mergeEnabled = $merge.Current.IsEnabled
    $box = $merge.Current.BoundingRectangle
    [Native]::MoveTo([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    Start-Sleep -Milliseconds 1500
    $mergeShot = Save-Screen 'lock-merge-tip'

    [Windows.Forms.SendKeys]::SendWait('^s')
    $owner = [uint32]$process.Id
    $dialog = Wait-Until { $found = [Native]::Dialog($owner); if ($found -ne [IntPtr]::Zero) { $found } } 90 'the save dialog'
    Start-Sleep -Seconds 2
    [Native]::Front($dialog)
    Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait('^a')
    Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait((Split-Path -Leaf $document))
    Start-Sleep -Milliseconds 500
    $typedShot = Save-Screen 'lock-save-typed'
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    try {
        [void](Wait-Until { Test-Path $document } 30 'the saved document')
    } catch {
        throw "$($_.Exception.Message); $typedShot; $(Save-Screen 'lock-not-saved')"
    }
    Start-Sleep -Seconds 1
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($document)
    try {
        $reader = New-Object IO.StreamReader($zip.GetEntry('document.json').Open())
        $json = $reader.ReadToEnd()
        $reader.Dispose()
    } finally {
        $zip.Dispose()
    }
    $lockedInFile = ([regex]::Matches($json, '"locked"\s*:\s*true')).Count

    # Copied from the locked layer, to paste into the locked group below.
    Invoke-Named $process 'Layer 1'
    Send-Keys $process '^a'
    Send-Keys $process '^c'
    Invoke-Named $process 'Layer 2'

    # A group shows the checkbox too, and its row the mark once locked.
    # Adding the group leaves the layer in it current.
    Invoke-Named $process $words['layer-add-group']
    Invoke-Named $process 'Group 1'
    Invoke-Named $process $words['layer-lock']
    $groupShot = Save-Screen 'lock-group'
    # Pasted beside the layer in the locked group, nothing is added.
    $layerNames = {
        Read-Automation {
            $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            @($root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
                ForEach-Object { $_.Current.Name } | Where-Object { $_ -match '^Layer \d+$' } | Sort-Object -Unique)
        } 15 'the layer names'
    }
    Invoke-Named $process 'Layer 2'
    $before = @(& $layerNames)
    Send-Keys $process '^v'
    $pasteNotice = Test-Named $process "$($words['paste-failed']) $($words['edit-locked'])"
    $pasted = @(& $layerNames).Count -ne $before.Count
    $pasteShot = Save-Screen 'lock-paste-notice'
    # Rows by the middle of their marks, the group's on its name's row.
    $groupMarks = Read-Automation {
        $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
        $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, $words['layer-locked'])
        @($root.FindAll([Windows.Automation.TreeScope]::Descendants, $match) |
            ForEach-Object { $_.Current.BoundingRectangle.Y + $_.Current.BoundingRectangle.Height / 2 })
    } 15 'the lock marks'
    $groupRow = (Find-Element $process { param($n) $n -eq 'Group 1' } 15 'the group row').Current.BoundingRectangle
    $groupMiddle = $groupRow.Y + $groupRow.Height / 2
    $groupMarked = @($groupMarks | Where-Object { [Math]::Abs($_ - $groupMiddle) -le 30 }).Count -eq 1
    $fainter = Test-Named $process $words['layer-locked-by-group']
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue

    $process = Start-App
    $launch = Start-Process -FilePath $app -ArgumentList "`"$document`"" -PassThru
    [void]$launch.WaitForExit(10000)
    [void](Find-Element $process { param($n) $n -like 'locked*' } 15 'the reopened tab')
    [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle).GetCurrentPattern(
        [Windows.Automation.WindowPattern]::Pattern).SetWindowVisualState(
        [Windows.Automation.WindowVisualState]::Maximized)
    Start-Sleep -Milliseconds 800
    $reopenedMark = Test-Named $process $words['layer-locked']
    $reopenShot = Save-Screen 'lock-reopened'
    Stop-Apps

    $detail = ("ink {0} at x {1}; mark {2}; after a stroke: ink {3}, notice {4}; after the move tool: x {5}, notice {6}; " +
        "merge enabled {7}; locked in file {8}; marks with a locked group {9}, one on its row {11}, fainter in it {12}; " +
        "motion fields off {13}; paste into the locked group: notice {14}, layers {16}, one added {15}; mark after reopening {10}; " +
        "$lockShot; $drawShot; $moveTool; $moveShot; $mergeShot; $groupShot; $pasteShot; $reopenShot") -f $drawn.Count, $drawn.Centre, $mark,
        $afterDraw.Count, $drawNotice, $afterMove.Centre, $moveNotice, $mergeEnabled, $lockedInFile, $groupMarks.Count, $reopenedMark, $groupMarked, $fainter, $fieldsOff,
        $pasteNotice, $pasted, $before.Count
    $unchanged = $drawn.Count -gt 0 -and [Math]::Abs($afterDraw.Count - $drawn.Count) -le $drawn.Count * 0.02 -and
        [Math]::Abs($afterMove.Centre - $drawn.Centre) -le 3
    if (-not ($unchanged -and $mark -and $drawNotice -and $moveNotice -and -not $mergeEnabled -and
            $lockedInFile -eq 1 -and $groupMarks.Count -eq 2 -and $groupMarked -and $fainter -and $fieldsOff -and
            $pasteNotice -and $before.Count -ge 2 -and -not $pasted -and $reopenedMark)) {
        throw $detail
    }
    $detail
}

# A thick short line registered as a brush tip is about six times as wide as
# tall, so its turn shows in how far a stroke's ink reaches: across a
# sideways stroke at 0° and 90°, and across a downward one that follows the
# stroke. The brush then gets a new name and is deleted from My Brushes.
Step 'An image brush tip from the layer' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle).GetCurrentPattern(
        [Windows.Automation.WindowPattern]::Pattern).SetWindowVisualState(
        [Windows.Automation.WindowVisualState]::Maximized)
    Start-Sleep -Milliseconds 800
    $words = Read-Words 'en'
    Send-Keys $process 'b'
    Set-Field $process 'Brush size' '40'
    Set-Field $process $words['canvas-zoom-percent'] '100'
    Start-Sleep -Milliseconds 500
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    $left = $paper.Left + [int]($w * 0.15)
    [Native]::Drag(@($left, ($left + 200)), @(($paper.Top + [int]($h * 0.1)), ($paper.Top + [int]($h * 0.1))))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 500
    $named = {
        Read-Automation {
            $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, 'Layer 1')
            @($root.FindAll([Windows.Automation.TreeScope]::Descendants, $match) |
                Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::RadioButton })
        } 15 'the brush cards named Layer 1'
    }
    Invoke-Word $process $words 'menu-edit'
    Invoke-Word $process $words 'edit-register-brush-tip'
    Invoke-Named $process $words['brush-mine']
    $cards = @(& $named)
    $angleField = Test-Named $process $words['tip-angle-name']
    $mineShot = Save-Screen 'tip-my-brushes'

    Set-Field $process 'Brush size' '120'
    # Ink in a 4px column across a sideways stroke, or a 4px row across a
    # downward one.
    $across = { param($X, $Y) [Native]::DarkIn($X - 2, $Y - 80, 4, 160) }
    $along = { param($X, $Y) [Native]::DarkIn($X - 80, $Y - 2, 160, 4) }
    $right = $paper.Left + [int]($w * 0.45)
    $middle = [int](($left + $right) / 2)
    $flat = $paper.Top + [int]($h * 0.35)
    [Native]::Drag(@($left, $right), @($flat, $flat))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $atZero = & $across $middle $flat
    Set-Field $process $words['tip-angle-name'] '90'
    $upright = $paper.Top + [int]($h * 0.6)
    [Native]::Drag(@($left, $right), @($upright, $upright))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $atNinety = & $across $middle $upright
    $turnedShot = Save-Screen 'tip-turned'

    Set-Field $process $words['tip-angle-name'] '0'
    Invoke-Named $process $words['tip-follow-name']
    $down = $paper.Left + [int]($w * 0.7)
    $top = $paper.Top + [int]($h * 0.25)
    $bottom = $paper.Top + [int]($h * 0.85)
    $half = [int](($top + $bottom) / 2)
    [Native]::Glide($down, $top)
    Start-Sleep -Milliseconds 50
    [Native]::Down()
    for ($y = $top; $y -le $half; $y += 4) { [Native]::Glide($down, $y); Start-Sleep -Milliseconds 4 }
    Start-Sleep -Milliseconds 300
    $whileDrawing = & $along $down ([int](($top + $half) / 2))
    $drawingShot = Save-Screen 'tip-while-drawing'
    for ($y = $half; $y -le $bottom; $y += 4) { [Native]::Glide($down, $y); Start-Sleep -Milliseconds 4 }
    Start-Sleep -Milliseconds 50
    [Native]::Up()
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $following = & $along $down $half
    $followShot = Save-Screen 'tip-following'

    $card = @(& $named)[0]
    $box = $card.Current.BoundingRectangle
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    Start-Sleep -Milliseconds 300
    [Native]::RightClick()
    $field = Wait-Until {
        $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
        foreach ($found in $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)) {
            $pattern = $null
            if ($found.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$pattern) -and $pattern.Current.Value -eq 'Layer 1') {
                return , $found
            }
        }
    } 15 'the name field of the brush'
    $menuShot = Save-Screen 'tip-brush-menu'
    $box = $field.Current.BoundingRectangle
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    [Native]::Down()
    [Native]::Up()
    Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('^a')
    [Windows.Forms.SendKeys]::SendWait('Leaf')
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Milliseconds 500
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    $renamed = Test-Named $process 'Leaf'
    $renamedShot = Save-Screen 'tip-renamed'

    $card = Find-Element $process { param($n) $n -eq 'Leaf' } 15 'the renamed brush'
    $box = $card.Current.BoundingRectangle
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    Start-Sleep -Milliseconds 300
    [Native]::RightClick()
    Start-Sleep -Milliseconds 500
    Invoke-Named $process $words['brush-delete']
    # Closed before confirming, the menu opens again from the start.
    [Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 500
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    Start-Sleep -Milliseconds 300
    [Native]::RightClick()
    Start-Sleep -Milliseconds 500
    $askedAgain = (Test-Named $process $words['brush-delete']) -and -not (Test-Named $process $words['brush-delete-confirm'])
    $reopenedShot = Save-Screen 'tip-menu-reopened'
    Invoke-Named $process $words['brush-delete']
    Invoke-Named $process $words['brush-delete-confirm']
    $gone = -not (Test-Named $process 'Leaf')
    # The brush in use was the one deleted, so the panel follows the first
    # built-in brush to its tab.
    Invoke-Named $process $words['brush-mine']
    $empty = Test-Named $process $words['brush-mine-empty']
    $deletedShot = Save-Screen 'tip-deleted'
    Stop-Apps

    $detail = ("cards named Layer 1: {0}; angle field {1}; ink across a sideways stroke at 0° {2}, at 90° {3}; " +
        "across a downward stroke that follows it {4}, while drawing {5}; renamed {6}; menu reopened from the start {9}; deleted {7}, empty note {8}; " +
        "$mineShot; $turnedShot; $drawingShot; $followShot; $menuShot; $renamedShot; $reopenedShot; $deletedShot") -f $cards.Count, $angleField,
        $atZero, $atNinety, $following, $whileDrawing, $renamed, $gone, $empty, $askedAgain
    if (-not ($cards.Count -eq 1 -and $angleField -and $atZero -gt 0 -and $atNinety -gt $atZero * 3 -and
            $following -gt 0 -and $following -lt $atNinety / 3 -and $whileDrawing -gt 0 -and $renamed -and $askedAgain -and $gone -and $empty)) {
        throw $detail
    }
    $detail
}

Step 'A pixel brush has no fade' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    $words = Read-Words 'en'
    $field = $words['stroke-fade-name']
    Send-Keys $process 'b'
    Set-Field $process 'Brush size' '24'
    Set-Field $process $words['canvas-zoom-percent'] '100'
    Start-Sleep -Milliseconds 500
    $paper = Find-Paper $process
    $x = [Math]::Max($paper.Left + 20, 480)
    $y = $paper.Top + [int](($paper.Bottom - $paper.Top) / 2)
    $column = { param($At, $Line) [Native]::DarkIn($x + $At - 2, $Line - 30, 4, 60) }
    $onPen = Test-Named $process $field
    Set-Field $process $field '300'
    Start-Sleep -Milliseconds 300
    Invoke-Named $process $words['brush-pixel']
    Invoke-Named $process $words['pixel-pencil']
    $onPixel = Test-Named $process $field
    $shot = Save-Screen 'fade-pixel-pencil'
    [Native]::Drag(@($x, ($x + 600)), @($y, $y))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $pixelPast = & $column 340 $y
    Invoke-Named $process $words['brush-pen']
    Invoke-Named $process $words['ink-pen']
    $back = Test-Named $process $field
    $line = $y - 90
    [Native]::Drag(@($x, ($x + 600)), @($line, $line))
    [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
    Start-Sleep -Milliseconds 700
    $penStart = & $column 30 $line
    $penPast = & $column 340 $line
    $backShot = Save-Screen 'fade-back-on-pen'
    Stop-Apps
    $detail = "field: ink pen $onPen, pixel pencil $onPixel, back $back; pixel stroke dark at 340px $pixelPast; ink pen again at 30px $penStart, 340px $penPast; $shot; $backShot"
    if (-not ($onPen -and -not $onPixel -and $back -and $pixelPast -gt 0 -and $penStart -gt 0 -and $penPast -eq 0)) {
        throw $detail
    }
    $detail
}

Step 'Navigator' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $words = Read-Words 'en'
    $process = Start-App
    Invoke-Named $process $words['navigator']
    $element = Find-Element $process { param($n) $n -eq $words['navigator-picture'] } 15 'the navigator picture'
    $box = $element.Current.BoundingRectangle
    $picture = [pscustomobject]@{
        Left = [int]$box.X; Top = [int]$box.Y; Right = [int]($box.X + $box.Width); Bottom = [int]($box.Y + $box.Height)
    }
    # Every second pixel of the picture, to count those a stroke changes.
    $read = {
        Start-Sleep -Milliseconds 700
        $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
        $pixels = New-Object System.Collections.Generic.List[int]
        for ($y = $picture.Top + 1; $y -lt $picture.Bottom - 1; $y += 2) {
            for ($x = $picture.Left + 1; $x -lt $picture.Right - 1; $x += 2) {
                $c = $bitmap.GetPixel($x, $y)
                $pixels.Add($c.R + $c.G + $c.B)
            }
        }
        $graphics.Dispose()
        $bitmap.Dispose()
        , $pixels
    }
    $before = & $read
    [void](Draw-Stroke $process)
    $after = & $read
    $changed = 0
    for ($i = 0; $i -lt $before.Count; $i++) {
        if ([Math]::Abs($after[$i] - $before[$i]) -gt 30) { $changed++ }
    }
    $shown = Save-Screen 'navigator'
    Set-Field $process $words['canvas-zoom-percent'] '400'
    # The middle of the view's outline in the picture, from its accent
    # pixels: it is drawn from where the canvas shows the document.
    $outline = {
        [Native]::MoveTo($picture.Right + 40, $picture.Bottom + 40)
        Start-Sleep -Milliseconds 700
        $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
        $sx = 0; $sy = 0; $count = 0
        for ($y = $picture.Top; $y -lt $picture.Bottom; $y++) {
            for ($x = $picture.Left; $x -lt $picture.Right; $x++) {
                $c = $bitmap.GetPixel($x, $y)
                if ($c.R -gt 200 -and $c.G -gt 140 -and $c.G -lt 230 -and $c.B -lt 140) { $sx += $x; $sy += $y; $count++ }
            }
        }
        $graphics.Dispose()
        $bitmap.Dispose()
        if ($count -eq 0) { throw "no outline in the picture; $(Save-Screen 'no-outline')" }
        [pscustomobject]@{ X = $sx / $count; Y = $sy / $count }
    }
    $cx = [int](($picture.Left + $picture.Right) / 2)
    $cy = [int](($picture.Top + $picture.Bottom) / 2)
    # Pressed outside the outline, which is about where the picture's middle
    # is, the view's middle jumps there.
    [Native]::Drag(@(($cx - 60), ($cx - 60)), @($cy, $cy))
    $left = & $outline
    [Native]::Drag(@(($cx + 40), ($cx + 40)), @($cy, $cy))
    $right = & $outline
    # Pressed 10 pixels right of the outline's middle and dragged 30 left:
    # the outline follows the drag to 10 right of the picture's middle,
    # instead of jumping to the press first and ending 20 right.
    [Native]::Drag(@(($cx + 50), ($cx + 35), ($cx + 20)), @($cy, $cy, $cy))
    $dragged = & $outline
    $moved = Save-Screen 'navigator-moved'
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $at = { param($point) "$([Math]::Round($point.X - $cx, 1)),$([Math]::Round($point.Y - $cy, 1))" }
    $detail = "picture $(Format-Rect $picture), $changed pixels changed by the stroke; outline middle from the picture's after a press 60 left $(& $at $left), after a press 40 right $(& $at $right), after a drag from 50 to 20 right $(& $at $dragged); $shown, $moved"
    $near = { param($point, $x) [Math]::Abs($point.X - ($cx + $x)) -le 2 -and [Math]::Abs($point.Y - $cy) -le 2 }
    if ($changed -lt 10 -or -not (& $near $left -60) -or -not (& $near $right 40) -or -not (& $near $dragged 10)) {
        throw $detail
    }
    $detail
}

Step 'Pixel art exports at its own size' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    $words = Read-Words 'en'
    Invoke-Word $process $words 'menu-edit'
    Invoke-Word $process $words 'pixel-mode'
    Start-Sleep -Milliseconds 500
    $sizes = foreach ($menu in 'file-export-frame', 'export-gif') {
        Invoke-Word $process $words 'menu-file'
        Invoke-Word $process $words $menu
        Start-Sleep -Milliseconds 500
        $value = (Find-Pattern $process $words['export-size'] @([Windows.Automation.ValuePattern]::Pattern)).Current.Value
        $shot = Save-Screen "pixel-$menu"
        Send-Keys $process '{ESC}'
        Start-Sleep -Milliseconds 300
        [pscustomobject]@{ Menu = $menu; Value = $value; Shot = $shot }
    }
    Stop-Apps
    $detail = ($sizes | ForEach-Object { "$($_.Menu): '$($_.Value)' $($_.Shot)" }) -join '; '
    if ($sizes | Where-Object { -not $_.Value.StartsWith($words['export-size-original']) }) {
        throw $detail
    }
    $detail
}

# Types $Text into the number field named $Name and moves on with Tab, as
# Enter would also press a dialog's OK.
function Set-Number($Process, [string] $Name, [string] $Text) {
    $element = Wait-Until {
        $root = [Windows.Automation.AutomationElement]::FromHandle($Process.MainWindowHandle)
        $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, $Name)
        foreach ($found in $root.FindAll([Windows.Automation.TreeScope]::Descendants, $match)) {
            $any = $null
            if ($found.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$any) -or
                $found.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$any)) {
                return , $found
            }
        }
    } 15 "a number field named '$Name'"
    $box = $element.Current.BoundingRectangle
    [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    [Native]::Down()
    [Native]::Up()
    Start-Sleep -Milliseconds 300
    [Windows.Forms.SendKeys]::SendWait('^a')
    [Windows.Forms.SendKeys]::SendWait($Text)
    [Windows.Forms.SendKeys]::SendWait('{TAB}')
    Start-Sleep -Milliseconds 500
}

Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class Blocks
{
    // The first frame's size, its dark pixels, and how many times x times
    // squares from the top left are not one colour.
    public static int[] Count(string path, int times)
    {
        using (var bitmap = new Bitmap(path))
        {
            int w = bitmap.Width, h = bitmap.Height;
            var data = bitmap.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            var pixels = new int[w * h];
            for (int y = 0; y < h; y++)
                Marshal.Copy(data.Scan0 + y * data.Stride, pixels, y * w, w);
            bitmap.UnlockBits(data);
            int dark = 0, broken = 0;
            for (int by = 0; by < h; by += times)
                for (int bx = 0; bx < w; bx += times)
                {
                    int first = pixels[by * w + bx];
                    bool same = true;
                    for (int y = by; y < by + times && y < h; y++)
                        for (int x = bx; x < bx + times && x < w; x++)
                        {
                            int c = pixels[y * w + x];
                            if (c != first) same = false;
                            if (((c >> 16) & 255) + ((c >> 8) & 255) + (c & 255) < 200) dark++;
                        }
                    if (!same) broken++;
                }
            return new[] { w, h, dark, broken };
        }
    }
}
'@

# Issue #24: a picture of 1000 x 1000 at pixel size 4 is drawn on a canvas
# of 250 x 250, shown at a whole zoom, and its GIF starts at 1000 x 1000.
Step 'Pixel size of a new pixel art document' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    $words = Read-Words 'en'
    $times = [char]0x00D7
    Invoke-Word $process $words 'menu-file'
    Invoke-Word $process $words 'file-new'
    Set-Number $process $words['size-width'] '1000'
    Set-Number $process $words['size-height'] '1000'
    $switch = Find-Pattern $process $words['pixel-mode'] @([Windows.Automation.TogglePattern]::Pattern)
    if ($switch.Current.ToggleState -ne [Windows.Automation.ToggleState]::On) {
        $switch.Toggle()
        Start-Sleep -Milliseconds 300
    }
    $one = Save-Screen 'new-pixel-size-1'
    Invoke-Named $process "4$times"
    $four = Save-Screen 'new-pixel-size-4'
    Invoke-Named $process $words['dialog-ok']
    Start-Sleep -Seconds 1
    $zoom = Get-Value $process $words['canvas-zoom-percent']
    $paper = Find-Paper $process
    $shown = $paper.Right - $paper.Left
    [void](Draw-Stroke $process)
    $drawn = Save-Screen 'pixel-size-4-drawn'
    Invoke-Word $process $words 'menu-file'
    Invoke-Word $process $words 'export-gif'
    Start-Sleep -Milliseconds 500
    $gif = (Find-Pattern $process $words['export-size'] @([Windows.Automation.ValuePattern]::Pattern)).Current.Value
    $dialog = Save-Screen 'pixel-size-4-gif'
    Send-Keys $process '{ESC}'
    Stop-Apps
    $detail = "zoom $zoom%, canvas shown $shown px wide, GIF '$gif'; $one; $four; $drawn; $dialog"
    $whole = $zoom -ge 200 -and $zoom % 100 -eq 0
    if (-not $whole -or [Math]::Abs($shown - 250 * $zoom / 100) -gt 3 -or -not $gif.StartsWith("1000 $times 1000")) {
        throw $detail
    }
    $detail
}

# Issue #24: pixel art on a canvas past 256 made at pixel size 2 and 4, so
# that its GIF is enlarged as many times. The file's first frame must be the chosen size, each pixel a
# block. The window starts at a smaller enlargement than asked when the
# asked one is over the export budget (1000 at 4 times in a Sandbox of the
# default memory; prepare.ps1 -MemoryInMB 16384 fits it), which is noted.
Step 'Enlarged pixel art GIFs of larger canvases' {
    $words = Read-Words 'en'
    $rows = foreach ($times in 2, 4) {
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
        Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
        $process = Start-App
        $owner = [uint32]$process.Id
        foreach ($edge in 512, 1000) {
            # A picture $times as large at pixel size $times: a canvas of
            # $edge, whose GIF window starts at that enlargement.
            Invoke-Word $process $words 'menu-file'
            Invoke-Word $process $words 'file-new'
            [void](Save-Screen "gif-new-$edge-x$times")
            Set-Number $process $words['size-width'] "$($edge * $times)"
            Set-Number $process $words['size-height'] "$($edge * $times)"
            $switch = Find-Pattern $process $words['pixel-mode'] @([Windows.Automation.TogglePattern]::Pattern)
            if ($switch.Current.ToggleState -ne [Windows.Automation.ToggleState]::On) {
                $switch.Toggle()
                Start-Sleep -Milliseconds 300
            }
            Invoke-Named $process "$times$([char]0x00D7)"
            Invoke-Named $process $words['dialog-ok']
            Start-Sleep -Seconds 1
            [void](Draw-Stroke $process)
            Invoke-Word $process $words 'menu-file'
            Invoke-Word $process $words 'export-gif'
            Start-Sleep -Milliseconds 500
            $chosen = (Find-Pattern $process $words['export-size'] @([Windows.Automation.ValuePattern]::Pattern)).Current.Value
            $shot = Save-Screen "gif-dialog-$edge-x$times"
            # "2048 x 2048  (400%)", with a multiplication sign
            $side = if ($chosen -match '^(\d+)') { [int]$Matches[1] } else { 0 }
            $got = [int]($side / $edge)
            $file = Join-Path $out "pixel-$edge-x$times.gif"
            $state = 'exported'
            try {
                Invoke-Named $process $words['export-confirm']
                # The first file dialog of a new Sandbox can take long.
                $dialog = Wait-Until { $found = [Native]::Dialog($owner); if ($found -ne [IntPtr]::Zero) { $found } } 90 'the save dialog'
                Start-Sleep -Seconds 2
                # The dialog can lose the first letters of a typed name, so
                # whatever new GIF lands in its folder is taken; a name it
                # refuses is typed again. Unfinished exports end in .tmp.
                $documents = [Environment]::GetFolderPath('MyDocuments')
                $before = @(Get-ChildItem $documents -Filter '*.gif' | ForEach-Object FullName)
                $new = { Get-ChildItem $documents -Filter '*.gif' | Where-Object { $before -notcontains $_.FullName } | Select-Object -First 1 }
                for ($try = 1; -not (& $new); $try++) {
                    $front = [Native]::Dialog($owner)
                    if ($try -gt 3 -or $front -eq [IntPtr]::Zero) {
                        $names = @(Get-ChildItem $documents | ForEach-Object Name) -join ', '
                        throw "no new GIF in $documents after $($try - 1) tries; there: $names"
                    }
                    if ($front -ne $dialog) {
                        # The message about the name, over the dialog.
                        [Native]::Front($front)
                        [Windows.Forms.SendKeys]::SendWait('{ENTER}')
                        Start-Sleep -Milliseconds 800
                    }
                    [Native]::Front($dialog)
                    Start-Sleep -Milliseconds 500
                    [Windows.Forms.SendKeys]::SendWait('%n')
                    Start-Sleep -Milliseconds 300
                    [Windows.Forms.SendKeys]::SendWait('^a')
                    Start-Sleep -Milliseconds 300
                    [Windows.Forms.SendKeys]::SendWait((Split-Path -Leaf $file))
                    Start-Sleep -Milliseconds 500
                    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
                    $deadline = (Get-Date).AddSeconds(90)
                    while ((Get-Date) -lt $deadline -and -not (& $new) -and [Native]::Dialog($owner) -eq $dialog) {
                        Start-Sleep -Milliseconds 500
                    }
                    if (-not (& $new) -and [Native]::Dialog($owner) -eq [IntPtr]::Zero) {
                        # The export runs once the dialog is gone.
                        [void](Wait-Until { & $new } 120 "a new GIF in $documents")
                    }
                }
                Copy-Item (& $new).FullName $file
                $w, $h, $dark, $broken = [Blocks]::Count($file, [Math]::Max($got, 1))
                $state = "${w}x$h, $dark dark pixels, $broken squares of ${got}x$got not one colour"
                if ($w -ne $side -or $h -ne $side -or $dark -eq 0 -or $broken -ne 0 -or $got -lt 2) {
                    $state = "wrong: $state"
                }
            } catch {
                $state = "not exported: $(Format-Error $_.Exception) $(Save-Screen "gif-failed-$edge-x$times")"
                for ($i = 0; $i -lt 3 -and [Native]::Dialog($owner) -ne [IntPtr]::Zero; $i++) {
                    [Native]::Front([Native]::Dialog($owner))
                    [Windows.Forms.SendKeys]::SendWait('{ESC}')
                    Start-Sleep -Milliseconds 800
                }
                Send-Keys $process '{ESC}'
            }
            $smaller = if ($got -ne $times) { ' (over the export budget, smaller)' } else { '' }
            [pscustomobject]@{ Ok = $state -notmatch '^(wrong|not exported)'; Text = "$edge at $($times)x: '$chosen'$smaller, $state, $shot" }
        }
        Stop-Apps
    }
    $detail = ($rows | ForEach-Object Text) -join '; '
    if ($rows | Where-Object { -not $_.Ok }) {
        throw $detail
    }
    $detail
}

Step 'Symmetry ruler' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    $middle = $paper.Left + [int]($w / 2)
    # Dark pixels right of the ruler's line, which is left out.
    $right = {
        [Native]::MoveTo($paper.Right + 40, $paper.Bottom + 40)
        Start-Sleep -Milliseconds 700
        $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
        $count = 0
        for ($y = $paper.Top + 2; $y -lt $paper.Bottom - 2; $y += 2) {
            for ($x = $middle + 15; $x -lt $paper.Right - 2; $x += 2) {
                $c = $bitmap.GetPixel($x, $y)
                if ($c.R + $c.G + $c.B -lt 200) { $count++ }
            }
        }
        $graphics.Dispose()
        $bitmap.Dispose()
        $count
    }
    # The ruler tool: a drag down the middle lays an upright line.
    Send-Keys $process 'r'
    Start-Sleep -Milliseconds 300
    $top = $paper.Top + [int]($h * 0.2)
    [Native]::Drag(@($middle, $middle), @($top, ($paper.Top + [int]($h * 0.6))))
    Start-Sleep -Milliseconds 300
    $switch = Find-Pattern $process 'Use the symmetry ruler' @([Windows.Automation.TogglePattern]::Pattern)
    $on = $switch.Current.ToggleState -eq [Windows.Automation.ToggleState]::On
    $placed = Save-Screen 'symmetry-placed'
    $before = & $right
    Send-Keys $process 'b'
    Start-Sleep -Milliseconds 300
    $inBrush = Test-Named $process 'Use the symmetry ruler'
    # On the left half only.
    [Native]::Drag(@(($paper.Left + [int]($w * 0.1)), ($paper.Left + [int]($w * 0.25)), ($paper.Left + [int]($w * 0.4))),
        @(($paper.Top + [int]($h * 0.2)), ($paper.Top + [int]($h * 0.35)), ($paper.Top + [int]($h * 0.25))))
    $after = & $right
    $mirrored = Save-Screen 'symmetry-mirror'
    # From the centre, the ruler tool moves it.
    Send-Keys $process 'r'
    Start-Sleep -Milliseconds 300
    $x = Get-Value $process 'Center X'
    [Native]::Drag(@($middle, ($middle + [int]($w * 0.2))), @($top, $top))
    Start-Sleep -Milliseconds 300
    $moved = Get-Value $process 'Center X'
    Set-Field $process 'Number of symmetry lines' '6'
    Send-Keys $process 'b'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.45)), ($paper.Left + [int]($w * 0.48))),
        @(($paper.Top + [int]($h * 0.6)), ($paper.Top + [int]($h * 0.85))))
    $six = Save-Screen 'symmetry-six-lines'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $detail = "placed on $on, switch under the brush $inBrush, dark pixels right of the line $before -> $after, centre x $x -> $moved; $placed; $mirrored; $six"
    if (-not $on -or $inBrush -or $before -gt 20 -or $after -lt 50 -or $moved - $x -lt 150) {
        throw $detail
    }
    $detail
}

Step 'The bucket fills where the symmetry ruler mirrors' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Find-Paper $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    $middle = $paper.Left + [int]($w / 2)
    # Dark pixels in a square the size of a sixth of the paper's height
    # around (x, y).
    $darkAround = {
        param([int] $x, [int] $y)
        [Native]::MoveTo($paper.Right + 40, $paper.Bottom + 40)
        Start-Sleep -Milliseconds 700
        $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
        $half = [int]($h / 12)
        $count = 0
        for ($j = $y - $half; $j -lt $y + $half; $j += 2) {
            for ($i = $x - $half; $i -lt $x + $half; $i += 2) {
                $c = $bitmap.GetPixel($i, $j)
                if ($c.R + $c.G + $c.B -lt 200) { $count++ }
            }
        }
        $graphics.Dispose()
        $bitmap.Dispose()
        $count
    }
    # An upright line down the middle.
    Send-Keys $process 'r'
    Start-Sleep -Milliseconds 300
    [Native]::Drag(@($middle, $middle), @(($paper.Top + [int]($h * 0.2)), ($paper.Top + [int]($h * 0.6))))
    # A closed box on the left, drawn again mirrored on the right.
    Send-Keys $process 'b'
    Start-Sleep -Milliseconds 300
    $left = $paper.Left + [int]($w * 0.15)
    $right = $paper.Left + [int]($w * 0.35)
    $top = $paper.Top + [int]($h * 0.3)
    $bottom = $paper.Top + [int]($h * 0.7)
    [Native]::Drag(@($left, $right, $right, $left, $left, ($left + 20)), @($top, $top, $bottom, $bottom, $top, $top))
    $inside = [int](($left + $right) / 2)
    $mirrored = 2 * $middle - $inside
    $row = [int](($top + $bottom) / 2)
    $before = & $darkAround $inside $row
    $beforeMirrored = & $darkAround $mirrored $row
    # The bucket inside the left box only.
    Send-Keys $process 'g'
    Start-Sleep -Milliseconds 300
    [Native]::Drag(@($inside, $inside), @($row, $row))
    Start-Sleep -Milliseconds 500
    $filled = & $darkAround $inside $row
    $filledMirrored = & $darkAround $mirrored $row
    $outside = & $darkAround $inside ($paper.Top + [int]($h * 0.88))
    $shot = Save-Screen 'symmetry-bucket'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    $detail = "dark around the box clicked $before -> $filled, around its mirror $beforeMirrored -> $filledMirrored, below both $outside; $shot"
    if ($filled -lt 100 -or $filledMirrored -lt 100 -or $outside -gt 20) {
        throw $detail
    }
    $detail
}

# The bucket's close gaps row, in both themes: an outline left open by more
# than the brush is filled alone at the widest setting, and at 0 the fill
# gets out of one like it.
Step 'Close gaps keeps the bucket in an open outline' {
    $words = Read-Words 'en'
    $details = @()
    foreach ($theme in @('dark', 'light')) {
        Stop-Apps
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
        Set-Content -Path (Join-Path $env:TEMP 'gui-settings.json') -Encoding ascii -Value "{`"format`": `"ugurugu.settings`", `"version`": 1, `"checkForUpdates`": false, `"theme`": `"$theme`"}"
        # Tall enough for the tool settings to show the row.
        $process = Start-App 2700 1560
        Send-Keys $process 'b'
        Set-Field $process 'Brush size' '6'
        Set-Field $process $words['canvas-zoom-percent'] '100'
        Start-Sleep -Milliseconds 500
        $pen = Save-Screen "gaps-$theme-pen"
        $paper = Find-Paper $process
        $w = $paper.Right - $paper.Left
        $h = $paper.Bottom - $paper.Top
        $top = $paper.Top + [int]($h * 0.3)
        $bottom = $paper.Top + [int]($h * 0.6)
        $row = [int](($top + $bottom) / 2)
        $dark = { param([int] $x, [int] $y) [Native]::DarkIn($x - 20, $y - 20, 40, 40) }
        # Two boxes, each ending 16 px short of where it started.
        $insides = foreach ($share in @(0.15, 0.55)) {
            $left = $paper.Left + [int]($w * $share)
            $right = $left + [int]($w * 0.25)
            [Native]::Drag(@($left, $right, $right, $left, $left), @($top, $top, $bottom, $bottom, ($top + 16)))
            Start-Sleep -Milliseconds 300
            [int](($left + $right) / 2)
        }
        $below = $paper.Top + [int]($h * 0.85)
        Send-Keys $process 'g'
        Start-Sleep -Milliseconds 300
        Set-Field $process $words['fill-gap'] '20'
        $widest = Get-Value $process $words['fill-gap']
        [Native]::Drag(@($insides[0], $insides[0]), @($row, $row))
        [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
        Start-Sleep -Milliseconds 700
        $kept = & $dark $insides[0] $row
        $keptBelow = & $dark $insides[0] $below
        $closed = Save-Screen "gaps-$theme-20"
        Set-Field $process $words['fill-gap'] '0'
        $off = Get-Value $process $words['fill-gap']
        [Native]::Drag(@($insides[1], $insides[1]), @($row, $row))
        [Native]::Glide($paper.Right + 40, $paper.Bottom + 40)
        Start-Sleep -Milliseconds 700
        $leaked = & $dark $insides[1] $row
        $leakedBelow = & $dark $insides[1] $below
        $open = Save-Screen "gaps-$theme-0"
        Stop-Apps
        $detail = "${theme}: the row reads $widest then $off; dark in 40x40 inside and below, at 20: $kept, $keptBelow; at 0: $leaked, $leakedBelow; $pen; $closed; $open"
        if ($widest -ne 20 -or $off -ne 0 -or $kept -lt 1500 -or $keptBelow -ne 0 -or $leaked -lt 1500 -or $leakedBelow -lt 1500) {
            throw $detail
        }
        $details += $detail
    }
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $details
}

Step 'Keyframes' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    Enable-AnimationTools $process
    $paper = Draw-Stroke $process
    $w = $paper.Right - $paper.Left
    $x = [int](($paper.Left + $paper.Right) / 2)
    $y = [int](($paper.Top + $paper.Bottom) / 2)
    $drawn = Get-Ink $process $paper
    # Frame 1: dragged right with the move tool.
    Send-Keys $process 'v'
    [Native]::Drag(@($x, ($x + [int]($w * 0.12)), ($x + [int]($w * 0.25))), @($y, $y, $y))
    $first = Get-Ink $process $paper
    # Frame 16: dragged back left.
    for ($i = 0; $i -lt 15; $i++) { Send-Keys $process '.' }
    $frame = Get-Value $process 'Current frame'
    [Native]::Drag(@($x, ($x - [int]($w * 0.12)), ($x - [int]($w * 0.25))), @($y, $y, $y))
    $later = Get-Ink $process $paper
    $row = Test-Named $process 'Keys of Layer 1: 2'
    $shot = Save-Screen 'keyframes'
    # Halfway between, on frame 8, the drawing is between the two.
    for ($i = 0; $i -lt 8; $i++) { Send-Keys $process ',' }
    $between = Get-Ink $process $paper
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $detail = "ink middle x: drawn $($drawn.Centre), frame 1 $($first.Centre), frame $frame $($later.Centre), frame 8 $($between.Centre); timeline row $row; $shot"
    $moved = $first.Centre - $drawn.Centre
    if ($frame -ne 16 -or -not $row -or $moved -lt $w * 0.2 -or [Math]::Abs($later.Centre - $drawn.Centre) -gt $w * 0.05 -or
        -not ($between.Centre -gt $later.Centre -and $between.Centre -lt $first.Centre)) {
        throw $detail
    }
    $detail
}

Step 'Cels and onion skin' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    Enable-AnimationTools $process
    $paper = Draw-Stroke $process
    $w = $paper.Right - $paper.Left
    $h = $paper.Bottom - $paper.Top
    Invoke-Named $process 'Make animation folder'
    for ($i = 0; $i -lt 3; $i++) { Send-Keys $process '.' }
    $words = Read-Words 'en'
    Invoke-Word $process $words 'menu-animation'
    Invoke-Word $process $words 'cel-new'
    Send-Keys $process 'b'
    [Native]::Drag(@(($paper.Left + [int]($w * 0.2)), ($paper.Left + [int]($w * 0.8))),
        @(($paper.Top + [int]($h * 0.2)), ($paper.Top + [int]($h * 0.25))))
    $row = Test-Named $process 'Cels of Animation 1, Cel 3 on this frame'
    $plain = Get-Ink $process $paper
    Send-Keys $process 'o'
    Start-Sleep -Milliseconds 800
    $onion = Get-Ink $process $paper
    $shot = Save-Screen 'cels-onion-skin'
    for ($i = 0; $i -lt 3; $i++) { Send-Keys $process ',' }
    $back = Test-Named $process 'Cels of Animation 1, Layer 1 on this frame'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $detail = "cel row on frame 4 $row, back on frame 1 $back; red pixels without onion skin $($plain.Red), with $($onion.Red); $shot"
    if (-not ($row -and $back) -or $onion.Red -le $plain.Red + 20) {
        throw $detail
    }
    $detail
}

Step 'Key opacity, pivot and onion settings' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    Enable-AnimationTools $process
    $paper = Draw-Stroke $process
    $drawn = Get-Ink $process $paper
    Send-Keys $process 'v'
    Send-Keys $process 'k'
    $pivot = Test-Named $process 'Pivot X'
    # Tool settings keep the height the layout gives them, so in this window
    # the key's rows below rotation are out of sight until scrolled to. A
    # field out of sight keeps the place it is laid out at, over the panel
    # below, so it is in sight once above the split under Tool settings.
    $rect = Get-Rect $process
    [Native]::MoveTo($rect.Left + 250, $rect.Top + 250)
    Start-Sleep -Milliseconds 300
    $match = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty, 'Key opacity')
    $split = Find-Element $process { param($n) $n -eq 'Height of the Tool settings panel' } 15 'the split under Tool settings'
    $bottom = $split.Current.BoundingRectangle.Top
    $inView = {
        $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
        $field = $root.FindFirst([Windows.Automation.TreeScope]::Descendants, $match)
        $box = if ($field) { $field.Current.BoundingRectangle }
        $box -and -not $box.IsEmpty -and $box.Top -gt $rect.Top + 100 -and $box.Bottom -lt $bottom
    }
    for ($notch = 0; $notch -lt 12 -and -not (& $inView); $notch++) {
        [Native]::Wheel(-1)
        Start-Sleep -Milliseconds 400
    }
    if (-not (& $inView)) {
        throw "Key opacity not in view after $notch notches; $(Save-Screen 'key-opacity-out-of-view')"
    }
    Set-Field $process 'Key opacity' '30'
    $faded = Get-Ink $process $paper
    $shot = Save-Screen 'key-opacity-pivot'
    $button = Wait-Until {
        $root = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
        $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
            Where-Object { ([string]$_.Current.Name) -like '*Onion skin' } | Select-Object -First 1
    } 15 'the onion skin button'
    $rect = $button.Current.BoundingRectangle
    [Native]::MoveTo([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
    Start-Sleep -Milliseconds 300
    [Native]::RightClick()
    Start-Sleep -Milliseconds 500
    $popup = Test-Named $process 'Frames before'
    $settings = Save-Screen 'onion-settings'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $detail = "dark pixels drawn $($drawn.Count), at 30% $($faded.Count); pivot field $pivot; onion settings $popup; $shot; $settings"
    if (-not ($pivot -and $popup) -or $drawn.Count -eq 0 -or $faded.Count -gt $drawn.Count / 4) {
        throw $detail
    }
    $detail
}

# At 100% so the glyphs are seen at their real size: the move tool, keys,
# onion skin, animation folder and new cel.
Step 'Animation icons at 100%' {
    $env:UGURUGU_UI_SCALE = '100'
    try {
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
        $process = Start-App
        Enable-AnimationTools $process
        [void](Draw-Stroke $process)
        Invoke-Named $process 'Make animation folder'
        Send-Keys $process 'v'
        Start-Sleep -Milliseconds 500
        $shot = Save-Screen 'animation-icons'
    } finally {
        Remove-Item Env:UGURUGU_UI_SCALE
        Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    }
    "move tool, key buttons, timeline and layer list; $shot"
}

Step 'Canvas size by dragging the frame' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    # The animation steps leave the move tool chosen, and its handles on the
    # middle of the paper's edges shorten what Find-Paper measures there.
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    $words = Read-Words 'en'
    Invoke-Word $process $words 'menu-edit'
    Invoke-Word $process $words 'edit-canvas-size'
    $width = Get-Value $process $words['canvas-size-width']
    $height = Get-Value $process $words['canvas-size-height']
    $paper = Find-Paper $process -Below
    $my = [int](($paper.Top + $paper.Bottom) / 2)
    [Native]::MoveTo($paper.Right, $my)
    Start-Sleep -Milliseconds 300
    [Native]::MoveTo($paper.Right + 1, $my)
    Start-Sleep -Milliseconds 300
    $cursor = [Native]::CursorName()
    # A quarter of the document's width further right.
    $by = [int](($paper.Right - $paper.Left) / 4)
    [Native]::Drag(@($paper.Right, ($paper.Right + $by)), @($my, $my))
    [Native]::MoveTo($paper.Right + $by + 60, $paper.Bottom + 60)
    Start-Sleep -Milliseconds 700
    $dragged = Get-Value $process $words['canvas-size-width']
    $shot = Save-Screen 'canvas-size-frame'
    $bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [Drawing.Point]::Empty, $bounds.Size)
    $added = $bitmap.GetPixel($paper.Right + [int]($by / 2), $my)
    $graphics.Dispose()
    $bitmap.Dispose()
    $paperShown = "$($added.R),$($added.G),$($added.B)" -eq $paper.Colour
    # The window is in front from the drag; Send-Keys taps Alt first, which
    # opens the menu bar.
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Seconds 1
    $after = Find-Paper $process
    $applied = Save-Screen 'canvas-size-applied'
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $wanted = $width * 1.25
    $ratio = ($after.Right - $after.Left) / ($after.Bottom - $after.Top)
    $detail = "edge cursor $cursor; width $width -> $dragged (about $([int]$wanted)), height $height; " +
        "added area in the paper colour $paperShown; applied ratio $([Math]::Round($ratio, 3)) " +
        "(wanted $([Math]::Round($dragged / $height, 3))); $shot; $applied"
    $close = { param($a, $b, $share) [Math]::Abs($a - $b) -le $b * $share }
    if (-not ($cursor -eq 'sizewe' -and (& $close $dragged $wanted 0.03) -and $paperShown -and
            (& $close $ratio ($dragged / $height) 0.02))) {
        throw $detail
    }
    $detail
}

# Issue #157: a 512 px stroke dragged across a 4096 px canvas at 1000 Hz
# fell behind the pointer when each sample was drawn on its own.
Step 'A wide brush keeps up with the pointer' {
    $words = Read-Words 'en'
    $results = foreach ($pair in @(@($null, 'Ink Pen', 0.5), @('Airbrush', 'Soft Airbrush', 0))) {
        $tab, $brush, $ahead = $pair
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
        Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
        # What the Sandbox was busy with while this step ran, and the app's
        # own frame and pen-up times: late in a full run the step is several
        # times slower than alone (docs/rust/evidence-log.md section 143), and the
        # app keeps only its last few logs.
        $busyBefore = Get-ProcessSeconds
        $freeBefore = Get-FreeMegabytes
        $env:UGURUGU_LOG = 'debug,wgpu_core=warn,wgpu_hal=warn,naga=warn'
        $process = Start-App 2400 1500
        Remove-Item Env:UGURUGU_LOG
        # Set-Field's Enter has left the dialog open in one run and gone
        # without the height field in the next, so the dialog is opened again
        # or confirmed as it is found.
        foreach ($field in 'canvas-size-width', 'canvas-size-height') {
            if (-not (Test-Named $process $words[$field])) {
                Invoke-Word $process $words 'menu-edit'
                Invoke-Word $process $words 'edit-canvas-size'
            }
            Set-Field $process $words[$field] '4096'
        }
        # Invoking OK through UI Automation left the dialog open in one run,
        # so it is clicked.
        if (Test-Named $process $words['canvas-size-height']) {
            $box = (Find-Element $process { param($n) $n -eq 'OK' } 15 "'OK'").Current.BoundingRectangle
            [Native]::Glide([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
            [Native]::Down()
            [Native]::Up()
        }
        # The window shows the new canvas once it has been drawn, which takes
        # longer the busier the Sandbox is: 1 s was not enough late in a full
        # run (docs/rust/evidence-log.md section 143).
        $clock = [Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 500
            $paper = Find-Paper $process
            $w = $paper.Right - $paper.Left
            $h = $paper.Bottom - $paper.Top
        } while ([Math]::Abs($w - $h) -gt 2 -and $clock.Elapsed.TotalSeconds -lt 30)
        $resized = [int]$clock.ElapsedMilliseconds
        $canvasShot = Save-Screen 'wide-brush-canvas'
        if ([Math]::Abs($w - $h) -gt 2) {
            Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
            throw "${brush}: the paper is $w x $h after $resized ms, not 4096 px square; $canvasShot"
        }
        Send-Keys $process 'b'
        # The pen's tab is the one shown at first.
        if ($tab) {
            Invoke-Named $process $tab
        }
        Invoke-Named $process $brush
        Set-Field $process 'Brush size' '512'
        $size = Get-Value $process 'Brush size'
        $radius = [int](256 * $w / 4096)
        $y = [int](($paper.Top + $paper.Bottom) / 2)
        $x0 = $paper.Left + $radius + 10
        $x1 = $paper.Right - $radius - 10
        # Ahead of the last sample by a share of the radius, which the
        # samples before it reach only as they near it: half for the pen, none
        # for the airbrush, whose soft edge stays light.
        $lead = [int]($radius * $ahead)
        $edge = @(($x1 + $lead - 2), ($y - 2), 4, 4)
        # The soft airbrush's grey is far from black.
        $limit = 200
        $before = [Native]::DarkIn($edge[0], $edge[1], $edge[2], $edge[3], $limit)
        $times = foreach ($run in 1..3) {
            $ms = [Native]::DragAndWait($x0, $y, $x1, $y, 1500, $edge[0], $edge[1], $edge[2], $edge[3], 10000, $limit)
            Start-Sleep -Milliseconds 500
            $shot = Save-Screen "wide-brush-$run"
            Send-Keys $process '^z'
            Start-Sleep -Milliseconds 500
            $ms
        }
        $appMegabytes = [int]((Get-AppProcess | Measure-Object WorkingSet64 -Sum).Sum / 1MB)
        $busy = Get-Busiest $busyBefore (Get-ProcessSeconds)
        Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
        $log = Get-ChildItem $logs -Filter '*.log' | Sort-Object LastWriteTime | Select-Object -Last 1
        $kept = Join-Path $out "wide-brush-$($brush -replace ' ', '-').log"
        Copy-Item $log.FullName $kept
        [pscustomobject]@{
            Detail = "$brush ${size}px: paper $w x $h shown $resized ms after OK, $lead px ahead of the end, dark before $before, end shown after (ms): $($times -join ', '); free memory $freeBefore MB before and $(Get-FreeMegabytes) MB after, the app held $appMegabytes MB, CPU seconds used: $busy; $canvasShot; $shot; $kept"
            Failed = $before -gt 0 -or $size -ne 512 -or ($times | Where-Object { $_ -lt 0 -or $_ -gt 150 })
        }
    }
    $detail = ($results | ForEach-Object Detail) -join '; '
    if ($results | Where-Object Failed) {
        throw $detail
    }
    $detail
}

# Photographs every panel, menu and dialog in each of $Languages; the files
# are named with $Tag first.
function Invoke-ScreenSet([string[]] $Languages, [string] $Tag = '') {
    $taken = @()
    $missed = @()
    foreach ($language in $Languages) {
        $words = Read-Words $language
        # Each shot starts from a fresh window, so one that fails leaves
        # nothing open for the next. Settings open with Ctrl+,, and their
        # pages are pressed by the whole name: "Files" in Korean and Japanese
        # starts the File menu's name too.
        $shots = [ordered]@{
            'main' = { param($p) }
            'menu-file' = { param($p) Invoke-Word $p $words 'menu-file' }
            'menu-edit' = { param($p) Invoke-Word $p $words 'menu-edit' }
            'menu-select' = { param($p) Invoke-Word $p $words 'menu-select' }
            'menu-layer' = { param($p) Invoke-Word $p $words 'menu-layer' }
            'menu-view' = { param($p) Invoke-Word $p $words 'menu-view' }
            'menu-animation' = { param($p) Invoke-Word $p $words 'menu-animation' }
            'menu-tools' = { param($p) Invoke-Word $p $words 'menu-tools' }
            'menu-window' = { param($p) Invoke-Word $p $words 'menu-window' }
            'menu-help' = { param($p) Invoke-Word $p $words 'menu-help' }
            'tool-eraser' = { param($p) Send-Keys $p 'e' }
            'tool-select' = { param($p) Send-Keys $p 'l' }
            'tool-wand' = { param($p) Send-Keys $p 'w' }
            'tool-fill' = { param($p) Send-Keys $p 'g' }
            'tool-text' = { param($p) Send-Keys $p 't' }
            'tool-eyedropper' = { param($p) Send-Keys $p 'i' }
            'tool-shape' = { param($p) Send-Keys $p 'u' }
            'tool-symmetry' = { param($p) Send-Keys $p 'r' }
            'tool-move-timeline' = {
                param($p)
                Enable-AnimationTools $p $language
                $paper = Draw-Stroke $p
                Send-Keys $p 'v'
                $x = [int](($paper.Left + $paper.Right) / 2)
                $y = [int](($paper.Top + $paper.Bottom) / 2)
                [Native]::Drag(@($x, ($x + 60)), @($y, ($y + 20)))
                Invoke-Word $p $words 'menu-animation'
                Invoke-Word $p $words 'animation-folder-make'
                Send-Keys $p 'o'
            }
            'pixel-mode' = { param($p) Invoke-Word $p $words 'menu-edit'; Invoke-Word $p $words 'pixel-mode' }
            'settings-general' = { param($p) Send-Keys $p '^,' }
            'settings-drawing' = { param($p) Send-Keys $p '^,'; Invoke-Named $p $words['settings-drawing'] }
            'settings-files' = { param($p) Send-Keys $p '^,'; Invoke-Named $p $words['settings-files'] }
            'settings-shortcuts' = { param($p) Send-Keys $p '^,'; Invoke-Named $p $words['settings-shortcuts'] }
            'settings-about' = { param($p) Invoke-Word $p $words 'menu-help'; Invoke-Word $p $words 'help-about' }
            'new-document' = { param($p) Send-Keys $p '^n' }
            'image-size' = { param($p) Invoke-Word $p $words 'menu-edit'; Invoke-Word $p $words 'edit-image-size' }
            'canvas-size' = { param($p) Invoke-Word $p $words 'menu-edit'; Invoke-Word $p $words 'edit-canvas-size' }
            'export-gif' = { param($p) Invoke-Word $p $words 'menu-file'; Invoke-Word $p $words 'export-gif' }
            'export-webp' = { param($p) Invoke-Word $p $words 'menu-file'; Invoke-Word $p $words 'export-webp' }
            'check-updates' = { param($p) Invoke-Word $p $words 'menu-help'; Invoke-Word $p $words 'help-check-updates'; Start-Sleep -Seconds 2 }
            'help' = { param($p) Send-Keys $p '{F1}'; Start-Sleep -Seconds 1 }
            'unsaved-changes' = { param($p) [void](Draw-Stroke $p); Send-Keys $p '^w' }
            'transform-box' = { param($p) [void](Draw-Stroke $p); Send-Keys $p '^a'; Send-Keys $p '^t' }
            'restyle' = { param($p) [void](Draw-Stroke $p); Send-Keys $p '^a'; Invoke-Word $p $words 'menu-select'; Invoke-Word $p $words 'restyle-selected' }
            'text-placed' = {
                param($p)
                $paper = Find-Paper $p
                Send-Keys $p 't'
                [Native]::Drag(@(($paper.Left + 80), ($paper.Left + 80)), @(($paper.Top + 80), ($paper.Top + 80)))
            }
        }
        foreach ($shot in $shots.GetEnumerator()) {
            Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
            Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
            try {
                $process = Start-App -Language $language
                & $shot.Value $process
                Start-Sleep -Milliseconds 700
                $taken += Save-Screen "$Tag$language-$($shot.Key)"
            } catch {
                $missed += "$Tag$language-$($shot.Key): $(Format-Error $_.Exception)"
            }
            Stop-Apps
            Start-Sleep -Milliseconds 500
        }
        # Work left by a window closed by force is offered back at the next
        # start.
        Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
        try {
            $process = Start-App -Language $language
            [void](Draw-Stroke $process)
            Start-Sleep -Seconds 5
            Stop-Apps
            Start-Sleep -Seconds 1
            $process = Start-App -Language $language
            [void](Find-Element $process { param($n) $n -eq $words['recovery-title'] } 20 'the recovery notice')
            $taken += Save-Screen "$Tag$language-recovery"
        } catch {
            $missed += "$Tag$language-recovery: $(Format-Error $_.Exception)"
        }
        Stop-Apps
    }
    if ($missed) {
        throw "missed $($missed.Count): $($missed -join ' // '); took $($taken.Count)"
    }
    "took $($taken.Count): $($taken -join ', ')"
}

Step 'Screen set' { Invoke-ScreenSet @('ko', 'en') }

# The Sandbox's display takes the host's scale and cannot be changed, so the
# app draws its interface at 100% itself (UGURUGU_UI_SCALE): the pixels of a
# 100% display. Text is laid out in points, so each language overflows or not
# alike at any scale.
Step 'Screen set at 100%' {
    $env:UGURUGU_UI_SCALE = '100'
    try {
        Invoke-ScreenSet @('ko', 'en', 'ja', 'zh-Hans') '100-'
    } finally {
        Remove-Item Env:UGURUGU_UI_SCALE
    }
}

Step 'Colour triangle' {
    Stop-Apps
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $taken = @()
    # At 100%, so the whole colour panel fits the window.
    $env:UGURUGU_UI_SCALE = '100'
    foreach ($language in @('ko', 'en')) {
        $words = Read-Words $language
        $process = Start-App -Language $language
        Invoke-Word $process $words 'color-field-triangle'
        Start-Sleep -Milliseconds 700
        $taken += Save-Screen "$language-color-triangle"
        Stop-Apps
        Start-Sleep -Milliseconds 500
    }
    Remove-Item Env:UGURUGU_UI_SCALE
    "took $($taken -join ', ')"
}

Step 'Every tab comes back after a crash' {
    $recovery = Join-Path $env:TEMP 'gui-recovery'
    Stop-Apps
    Remove-Item -Recurse -Force $recovery -ErrorAction SilentlyContinue
    $process = Start-App
    [void](Draw-Stroke $process)
    # A second tab, at the size offered, with a stroke of its own.
    Send-Keys $process '^n'
    Send-Keys $process '{ENTER}'
    Start-Sleep -Seconds 1
    [void](Draw-Stroke $process)
    # Written 3 s after editing pauses, the tab not shown too.
    Start-Sleep -Seconds 6
    $written = @(Get-ChildItem -Path $recovery -Recurse -Filter '*.ugurugu' |
        ForEach-Object { Split-Path -Leaf $_.DirectoryName } | Sort-Object -Unique)
    Stop-Process -Id $process.Id -Force
    Start-Sleep -Seconds 1
    $crashed = @(Get-ChildItem $recovery -Directory | ForEach-Object { $_.Name })
    $again = Start-App
    # Each document is asked about in turn.
    foreach ($document in 1..2) {
        Press $again 'Recover' 20
        Start-Sleep -Seconds 1
    }
    # Written again here 3 s after.
    Start-Sleep -Seconds 6
    $own = @(Get-ChildItem $recovery -Directory | Where-Object { $_.Name -notin $crashed })
    $tabs = @(foreach ($folder in $own) {
            Get-ChildItem $folder.FullName -Directory | Where-Object { Get-ChildItem $_.FullName -Filter '*.ugurugu' }
        })
    $left = @(Get-ChildItem $recovery -Directory | Where-Object { $_.Name -in $crashed }).Count
    $shot = Save-Screen 'tabs-recovered'
    Stop-Apps
    $detail = "written before the crash: $($written -join ', '); recovered and written again: $($tabs.Count); crashed folders left: $left; $shot"
    if ($written.Count -ne 2 -or $tabs.Count -ne 2 -or $left -ne 0) {
        throw $detail
    }
    $detail
}

Step 'A tab keeps its drawing while another is shown' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $paper = Draw-Stroke $process
    Start-Sleep -Seconds 1
    $area = @($paper.Left, $paper.Top, ($paper.Right - $paper.Left), ($paper.Bottom - $paper.Top))
    $drawn = [Native]::DarkIn($area[0], $area[1], $area[2], $area[3])
    Send-Keys $process '^n'
    Send-Keys $process '{ENTER}'
    Start-Sleep -Seconds 1
    $empty = [Native]::DarkIn($area[0], $area[1], $area[2], $area[3])
    Send-Keys $process '^+{TAB}'
    Start-Sleep -Seconds 1
    $back = [Native]::DarkIn($area[0], $area[1], $area[2], $area[3])
    $shot = Save-Screen 'tab-back'
    Stop-Apps
    $detail = "dark pixels: drawn $drawn, new tab $empty, back $back; $shot"
    # The new tab's canvas may be another size, with the dark surround in
    # the area, so it only has to look different.
    if ($drawn -lt 100 -or $empty -eq $drawn -or [Math]::Abs($back - $drawn) * 50 -gt $drawn) {
        throw $detail
    }
    $detail
}

Step 'Tab moves the keyboard focus through the controls' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    $walks = @()
    foreach ($place in @('main', 'settings')) {
        if ($place -eq 'settings') {
            Send-Keys $process '^,'
            Start-Sleep -Seconds 1
        }
        # Send-Keys taps Alt to take the front, which puts the focus on the
        # menu bar; Escape leaves it there, and settings, which Escape would
        # close, are in front already. Then Tab alone is sent.
        if ($place -eq 'main') {
            Send-Keys $process '{ESC}'
        }
        $names = @()
        foreach ($press in 1..14) {
            [Windows.Forms.SendKeys]::SendWait('{TAB}')
            Start-Sleep -Milliseconds 300
            $names += [string][Windows.Automation.AutomationElement]::FocusedElement.Current.Name
        }
        $walks += [pscustomobject]@{ Place = $place; Names = $names }
    }
    $shot = Save-Screen 'tab-focus'
    Stop-Apps
    $detail = ($walks | ForEach-Object { "$($_.Place): $($_.Names -join ' > ')" }) -join ' // '
    foreach ($walk in $walks) {
        if (@($walk.Names | Where-Object { $_ } | Sort-Object -Unique).Count -lt 5) {
            throw "focus stays put; $detail; $shot"
        }
    }
    "$detail; $shot"
}

Step 'A file opened from outside becomes a tab of the open window' {
    Stop-Apps
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $document = Join-Path $env:TEMP 'handed.ugurugu'
    & (Join-Path $in 'ugu-doc.exe') fixture 1 $document | Out-Null
    $process = Start-App
    [void][Native]::ShowWindow($process.MainWindowHandle, 6)
    Start-Sleep -Seconds 1
    $launch = Start-Process -FilePath $app -ArgumentList "`"$document`"" -PassThru
    $exited = $launch.WaitForExit(10000)
    Start-Sleep -Seconds 1
    $windows = @(Get-AppProcess).Count
    $restored = -not [Native]::IsIconic($process.MainWindowHandle)
    $front = [Native]::GetForegroundWindow() -eq $process.MainWindowHandle
    $tab = [bool](Find-Element $process { param($n) $n -like 'handed*' } 15 'the new tab')
    $shot = Save-Screen 'handed-over'
    Stop-Apps
    $detail = "launcher exited: $exited (code $(if ($exited) { $launch.ExitCode })); windows: $windows; restored: $restored; in front: $front; tab: $tab; $shot"
    if (-not $exited -or $launch.ExitCode -ne 0 -or $windows -ne 1 -or -not $restored -or -not $front -or -not $tab) {
        throw $detail
    }
    $detail
}

# What the app spends while its drawing wobbles on screen, minimized and
# under another window (docs/rust/evidence.md section 65).
Step 'CPU while the window is hidden' {
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    $process = Start-App
    $null = Draw-Stroke $process
    Start-Sleep -Seconds 2
    $spent = {
        $process.Refresh()
        $before = $process.TotalProcessorTime
        Start-Sleep -Seconds 5
        $process.Refresh()
        [int](($process.TotalProcessorTime - $before).TotalMilliseconds)
    }
    $shown = & $spent
    [void][Native]::ShowWindow($process.MainWindowHandle, 6)
    Start-Sleep -Seconds 1
    $minimized = & $spent
    [void][Native]::ShowWindow($process.MainWindowHandle, 9)
    Start-Sleep -Seconds 1
    $cover = New-Object Windows.Forms.Form
    $cover.WindowState = 'Maximized'
    $cover.TopMost = $true
    $cover.Show()
    Start-Sleep -Seconds 1
    $covered = & $spent
    $cover.Close()
    Get-AppProcess | ForEach-Object { Stop-Process -Id $_.Id -Force }
    Remove-Item -Recurse -Force (Join-Path $env:TEMP 'gui-recovery') -ErrorAction SilentlyContinue
    "CPU ms in 5 s while wobbling: shown $shown, minimized $minimized, under a maximized window $covered"
}

Step 'The window opens where it closed' {
    Stop-Apps
    Remove-Item -Force (Join-Path $env:TEMP 'gui-settings.json') -ErrorAction SilentlyContinue
    $process = Start-App
    [void][Native]::SetWindowPos($process.MainWindowHandle, [IntPtr]::Zero, 300, 200, 1100, 700, 4)
    Start-Sleep -Seconds 1
    Close-App $process
    $reopen = {
        Start-Process -FilePath $app | Out-Null
        $process = Wait-Window
        [void](Get-Value $process (Read-Words 'en')['canvas-zoom-percent'])
        Start-Sleep -Seconds 1
        $process
    }
    $process = & $reopen
    $first = Format-Rect (Get-Rect $process)
    [void][Native]::ShowWindow($process.MainWindowHandle, 3)
    Start-Sleep -Seconds 1
    Close-App $process
    $process = & $reopen
    $maximized = [Native]::IsZoomed($process.MainWindowHandle)
    [void][Native]::ShowWindow($process.MainWindowHandle, 9)
    Start-Sleep -Seconds 1
    $restored = Format-Rect (Get-Rect $process)
    $shot = Save-Screen 'window-place'
    Close-App $process
    $expected = '300,200,1400,900'
    $detail = "reopened at $first; maximized again: $maximized; restored to $restored; $shot"
    if ($first -ne $expected -or -not $maximized -or $restored -ne $expected) {
        throw $detail
    }
    $detail
}

if (Test-Path $logs) {
    Write-Host "Logs in $logs"
}
Write-Host "Done: $(Join-Path $out 'results.md')"
