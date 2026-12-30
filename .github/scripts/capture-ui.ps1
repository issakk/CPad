# Launches the freshly built CPad, drives a few common UI states and saves
# screenshots as workflow artifacts for manual visual review.
$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Win32Auto {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT point);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
    public static void Click(IntPtr hwnd, int x, int y) {
        POINT p; p.X = x; p.Y = y;
        ClientToScreen(hwnd, ref p);
        SetCursorPos(p.X, p.Y);
        System.Threading.Thread.Sleep(100);
        mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(80);
        mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero);
    }
    public static void MoveTo(IntPtr hwnd, int x, int y) {
        POINT p; p.X = x; p.Y = y;
        ClientToScreen(hwnd, ref p);
        SetCursorPos(p.X, p.Y);
    }
}
"@

New-Item -ItemType Directory -Force -Path ui-snapshot | Out-Null
$proc = Start-Process -FilePath (Resolve-Path 'target\release\cpad.exe') -PassThru
try {
    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 40; $i++) {
        Start-Sleep -Milliseconds 500
        $proc.Refresh()
        $hwnd = $proc.MainWindowHandle
        if ($hwnd -ne [IntPtr]::Zero) { break }
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw 'CPad main window did not appear' }

    [Win32Auto]::ShowWindow($hwnd, 5) | Out-Null
    [Win32Auto]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, 0, 0, 0x0001 -bor 0x0040) | Out-Null
    [Win32Auto]::SetForegroundWindow($hwnd) | Out-Null
    Start-Sleep -Seconds 2

    function Save-Shot([string]$Name) {
        $rect = New-Object Win32Auto+RECT
        [Win32Auto]::GetWindowRect($hwnd, [ref]$rect) | Out-Null
        $width = $rect.Right - $rect.Left
        $height = $rect.Bottom - $rect.Top
        $bmp = New-Object System.Drawing.Bitmap $width, $height
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $g.GetHdc()
        [Win32Auto]::PrintWindow($hwnd, $hdc, 2) | Out-Null
        $g.ReleaseHdc($hdc)
        $g.Dispose()
        $bmp.Save("ui-snapshot/$Name.png", [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()

        $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $full = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
        $fg = [System.Drawing.Graphics]::FromImage($full)
        $fg.CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
        $fg.Dispose()
        $full.Save("ui-snapshot/$Name-screen.png", [System.Drawing.Imaging.ImageFormat]::Png)
        $full.Dispose()
        Write-Host "Captured $Name"
    }

    Save-Shot 'initial'

    # Fit the window inside the runner's 1024x768 screen so every control is visible.
    [Win32Auto]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, 1000, 710, 0x0004) | Out-Null
    Start-Sleep -Milliseconds 800
    Save-Shot 'initial-fit'

    # Open the File menu (in-window menu bar, client coordinates).
    [Win32Auto]::Click($hwnd, 25, 14)
    Start-Sleep -Milliseconds 500
    Save-Shot 'file-menu'
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 400

    # Focus the editor, type text, then add a second tab with more text.
    [Win32Auto]::Click($hwnd, 600, 250)
    Start-Sleep -Milliseconds 300
    [System.Windows.Forms.SendKeys]::SendWait('First line{ENTER}Second line{ENTER}Third line')
    Start-Sleep -Milliseconds 500
    Save-Shot 'typed'

    [System.Windows.Forms.SendKeys]::SendWait('^n')
    Start-Sleep -Milliseconds 500
    [System.Windows.Forms.SendKeys]::SendWait('Second tab content')
    Start-Sleep -Milliseconds 500
    Save-Shot 'two-tabs'

    [System.Windows.Forms.SendKeys]::SendWait('^h')
    Start-Sleep -Milliseconds 600
    Save-Shot 'replace-bar'
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Start-Sleep -Milliseconds 300

    # A long line should bring back the horizontal scrollbar.
    [Win32Auto]::Click($hwnd, 600, 300)
    Start-Sleep -Milliseconds 300
    [System.Windows.Forms.SendKeys]::SendWait('x' * 200)
    Start-Sleep -Milliseconds 600
    Save-Shot 'long-line'

    # 设置 -> 外观 -> 深色
    [Win32Auto]::Click($hwnd, 310, 14)
    Start-Sleep -Milliseconds 500
    Save-Shot 'settings-menu'
    [Win32Auto]::MoveTo($hwnd, 350, 49)
    Start-Sleep -Milliseconds 700
    Save-Shot 'settings-submenu'
    [Win32Auto]::Click($hwnd, 540, 101)
    Start-Sleep -Milliseconds 900
    Save-Shot 'dark'
    # Click outside the open menu to dismiss it and bring the editor back.
    [Win32Auto]::Click($hwnd, 720, 420)
    Start-Sleep -Milliseconds 600
    Save-Shot 'dark-editor'

    # Toggle wrap and the folder panel from the toolbar while in dark mode.
    [Win32Auto]::Click($hwnd, 380, 47)
    Start-Sleep -Milliseconds 500
    Save-Shot 'dark-wrap-on'
    [Win32Auto]::Click($hwnd, 406, 47)
    Start-Sleep -Milliseconds 500
    Save-Shot 'dark-sidebar-hidden'
}
finally {
    if ($proc -and -not $proc.HasExited) {
        $proc.CloseMainWindow() | Out-Null
        Start-Sleep -Milliseconds 800
        if (-not $proc.HasExited) { $proc.Kill() }
    }
}
