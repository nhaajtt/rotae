# Drives a real File Explorer window that this script opens on a new folder of made-up files, and
# nothing else: Shift-drag of a file from it onto the wheel (the drop must leave the file where it is),
# and Ctrl+Shift+Space on a selected file (the list of actions must open). The window is closed at the end.
#
#   powershell -File tests/drag/explorer-test.ps1 -Exe src-tauri/target/debug/rotae.exe
param([Parameter(Mandatory)][string]$Exe, [switch]$Force)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Threading;
public static class M {
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern void mouse_event(uint f,int dx,int dy,uint d,UIntPtr x);
 [DllImport("user32.dll")] public static extern void keybd_event(byte vk,byte sc,uint f,UIntPtr x);
 [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
 [DllImport("user32.dll")] static extern bool GetCursorPos(out P p);
 [StructLayout(LayoutKind.Sequential)] public struct P { public int X,Y; }
 public static void Pos(int x,int y){ mouse_event(0x8001,(int)((x+0.5)*65536/GetSystemMetrics(0)),(int)((y+0.5)*65536/GetSystemMetrics(1)),0,UIntPtr.Zero);}
 public static void MoveTo(int x,int y,int step,int delay){ P p; GetCursorPos(out p); double dx=x-p.X,dy=y-p.Y,d=Math.Sqrt(dx*dx+dy*dy); int n=Math.Max(1,(int)(d/step)); for(int i=1;i<=n;i++){Pos((int)(p.X+dx*i/n),(int)(p.Y+dy*i/n)); Thread.Sleep(delay);} }
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
 public static bool Dragging(){ return FindWindow("SysDragImage", null) != IntPtr.Zero; }
 [StructLayout(LayoutKind.Sequential)] public struct GTI { public int cb, flags; public IntPtr active, focus, capture, menu, move, caret; public int l,t,r,b; }
 [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid, ref GTI g);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
 public static string Capture(IntPtr h){ uint pid; uint tid = GetWindowThreadProcessId(h, out pid); var g = new GTI(); g.cb = System.Runtime.InteropServices.Marshal.SizeOf(g); GetGUIThreadInfo(tid, ref g); return "capture=" + g.capture + " focus=" + g.focus + " flags=" + g.flags; }
 [StructLayout(LayoutKind.Sequential)] struct L { public uint cb,t; }
 [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref L l);
 public static int IdleMs(){ var l=new L(); l.cb=8; GetLastInputInfo(ref l); return Environment.TickCount-(int)l.t; }
 public static void Click(){ mouse_event(2,0,0,0,UIntPtr.Zero); mouse_event(4,0,0,0,UIntPtr.Zero); }
 public static void Down(){mouse_event(2,0,0,0,UIntPtr.Zero);} public static void Up(){mouse_event(4,0,0,0,UIntPtr.Zero);}
 public static void Key(byte vk,bool down){keybd_event(vk,0,down?0u:2u,UIntPtr.Zero);}
}
'@
[M]::SetProcessDPIAware() | Out-Null
if (-not $Force -and [M]::IdleMs() -lt 60000) { Write-Host 'the owner is using the mouse or keyboard; not now'; exit 3 }
$work = Join-Path $env:TEMP ('rotae-explorer-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory "$work\files", "$work\data" | Out-Null
Add-Type -AssemblyName System.Drawing
$bmp = New-Object Drawing.Bitmap 64, 48; $g = [Drawing.Graphics]::FromImage($bmp); $g.Clear([Drawing.Color]::Firebrick); $g.Dispose(); $bmp.Save("$work\files\a.png", [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
Set-Content "$work\files\b.txt" 'made up'
$title = "$work\files - File Explorer"
$env:ROTAE_TEST_FILES_MS = "6000"; $env:ROTAE_DATA_DIR = "$work\data"; $env:ROTAE_TEST_ONLY_TITLE = $title
$app = Start-Process $Exe -PassThru
$log = "$work\data\data\logs\rotae.log"
$bad = 0
function Check($ok, $name, $why) { if ($ok) { Write-Host "pass  $name" } else { Write-Host "FAIL  $name : $why"; $script:bad++ } }
function LogText { if (Test-Path $log) { [IO.File]::ReadAllText($log) } else { '' } }
$win = $null
try {
    $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt 60000 -and (LogText) -notmatch 'mouse hook installed') { Start-Sleep -Milliseconds 200 }; Start-Sleep 4
    Start-Process explorer.exe "`"$work\files`"" | Out-Null
    $root = [Windows.Automation.AutomationElement]::RootElement
    for ($i = 0; $i -lt 40 -and -not $win; $i++) { Start-Sleep -Milliseconds 250; foreach ($w in $root.FindAll('Children', [Windows.Automation.Condition]::TrueCondition)) { if ($w.Current.Name -eq $title) { $win = $w } } }
    if (-not $win) { Check $false 'explorer window' 'it did not open'; throw 'no window' }
    $tp = $win.GetCurrentPattern([Windows.Automation.TransformPattern]::Pattern); $tp.Move(300, 200); $tp.Resize(1000, 650); Start-Sleep 1
    $cond = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::ListItem)
    $item = $win.FindAll('Descendants', $cond) | Where-Object { $_.Current.Name -like 'a.png*' } | Select-Object -First 1
    $r = $item.Current.BoundingRectangle; $x = [int]($r.X + 30); $y = [int]($r.Y + $r.Height / 2)

    # the drag comes first (the keyboard list opens the hub window, which would take the focus from
    # the Explorer window): Shift + drag the picture out at three speeds, as a hand would
    function Drag-Out($step, $delay, $drop) {
        [M]::MoveTo($x, $y, 40, 4); [M]::Click(); Start-Sleep -Milliseconds 500
        $mark = (LogText).Length
        [M]::Key(0x10, $true); Start-Sleep -Milliseconds 80; [M]::Down()
        [M]::MoveTo($x + 14, $y + 4, $step, $delay); [M]::MoveTo($x + 90, $y + 50, $step, $delay)
        # a hand is never perfectly still
        for ($j = 0; $j -lt 12; $j++) { [M]::MoveTo($x + 90 + ($j % 2) * 3, $y + 50 + ($j % 3), 1, 2); Start-Sleep -Milliseconds 60 }
        $opened = (LogText).Substring($mark) -match 'the drag carries 1 file'
        if ($drop) { [M]::MoveTo($x + 60, $y + 40, 6, 8); Start-Sleep -Milliseconds 200; [M]::MoveTo($x + 4, $y + 2, 6, 8); Start-Sleep -Milliseconds 300 }
        else { [M]::Key(0x1B, $true); [M]::Key(0x1B, $false); Start-Sleep -Milliseconds 200 }
        [M]::Up(); [M]::Key(0x10, $false); Start-Sleep -Milliseconds 2500
        return $opened
    }
    Check (Drag-Out 3 8 $false) 'wheel from Explorer, slow drag, cancelled' 'the wheel did not learn the dragged file'
    Check (Drag-Out 12 3 $false) 'wheel from Explorer, quick drag, cancelled' 'the wheel did not learn the dragged file'
    Check ((@(Get-ChildItem "$work\files").Count -eq 2)) 'a cancelled drag leaves the folder as it was' 'a file was made, moved or deleted'
    # let go in the middle of the wheel: the picture is turned into a JPEG next to the original
    Check (Drag-Out 60 2 $true) 'wheel from Explorer, jumpy drag, dropped' 'the wheel did not learn the dragged file'
    $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt 20000 -and -not (Get-ChildItem "$work\files" -Filter *.jpg)) { Start-Sleep -Milliseconds 300 }
    $jpg = @(Get-ChildItem "$work\files" -Filter *.jpg)
    Check ((Test-Path "$work\files\a.png") -and (Test-Path "$work\files\b.txt")) 'the drop keeps the originals' 'an original is gone'
    Check ($jpg.Count -eq 1 -and $jpg[0].Name -like 'a*') 'the action ran on the dragged file' "found: $($jpg.Name -join ', ')"
    if ($jpg.Count -eq 1) {
        $im = [Drawing.Image]::FromFile($jpg[0].FullName); Check ($im.Width -eq 64 -and $im.Height -eq 48) 'the copy is a picture of the same size' "$($im.Width)x$($im.Height)"; $im.Dispose()
    }

    # the keyboard way: select the file, Ctrl+Shift+Space
    [M]::MoveTo($x, $y, 40, 4); [M]::Click(); Start-Sleep -Milliseconds 400
    $mark = (LogText).Length
    [M]::Key(0x11, $true); [M]::Key(0x10, $true); [M]::Key(0x20, $true); [M]::Key(0x20, $false); [M]::Key(0x10, $false); [M]::Key(0x11, $false)
    Start-Sleep -Milliseconds 2500
    Check ((LogText).Substring($mark) -match 'keyboard list: 1 file') 'Ctrl+Shift+Space' 'the list did not open for the selected file'
    [M]::Key(0x1B, $true); [M]::Key(0x1B, $false); Start-Sleep -Milliseconds 400
}
finally {
    try { [M]::Key(0x10, $false); [M]::Up() } catch {}
    try { if ($win) { $win.GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern).Close() } } catch {}
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "$bad failed"
exit [int]($bad -gt 0)
