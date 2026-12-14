# Drives real Shift-drags of made-up files from a window of its own into a copy of Rotae that has its
# own data folder, and checks that the wheel never stays on screen and never keeps the number keys.
#
#   powershell -File tests/drag/drag-test.ps1 -Exe src-tauri/target/debug/rotae.exe
#
# The test copy answers only to drags that start in the window titled "Rotae drag test source"
# (ROTAE_TEST_ONLY_TITLE), so nothing the owner does on the desktop is touched. Every drag starts and
# ends inside that window (it has no drop target), so no file is ever dropped on the desktop.
# The files are made up under a new folder in %TEMP%. It moves the real mouse for about a minute.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
$work = Join-Path $env:TEMP ('rotae-drag-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path "$work\data", "$work\files" | Out-Null
Set-Content "$work\files\made-up.txt" 'made-up file for the drag test'
Set-Content "$work\files\made-up-2.txt" 'second made-up file'

Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

/// A source that offers its files the way a mail program does: no path, only names and bytes.
public class VData : System.Runtime.InteropServices.ComTypes.IDataObject {
    public string Name; public byte[] Bytes;
    short G = (short)DataFormats.GetFormat("FileGroupDescriptorW").Id, C = (short)DataFormats.GetFormat("FileContents").Id;
    public void GetData(ref System.Runtime.InteropServices.ComTypes.FORMATETC f, out System.Runtime.InteropServices.ComTypes.STGMEDIUM m) {
        m = new System.Runtime.InteropServices.ComTypes.STGMEDIUM(); byte[] b;
        if (f.cfFormat == G) {
            b = new byte[4 + 592]; b[0] = 1; b[4 + 36] = 0x80;
            var n = System.Text.Encoding.Unicode.GetBytes(Name); Array.Copy(n, 0, b, 4 + 72, n.Length);
        } else if (f.cfFormat == C && f.lindex == 0) b = Bytes; else throw new COMException("no such format", unchecked((int)0x80040064));
        IntPtr h = Marshal.AllocHGlobal(b.Length); Marshal.Copy(b, 0, h, b.Length);
        m.tymed = System.Runtime.InteropServices.ComTypes.TYMED.TYMED_HGLOBAL; m.unionmember = h;
    }
    public void GetDataHere(ref System.Runtime.InteropServices.ComTypes.FORMATETC f, ref System.Runtime.InteropServices.ComTypes.STGMEDIUM m) { throw new NotImplementedException(); }
    public int QueryGetData(ref System.Runtime.InteropServices.ComTypes.FORMATETC f) { return (f.cfFormat == G || f.cfFormat == C) ? 0 : unchecked((int)0x80040064); }
    public int GetCanonicalFormatEtc(ref System.Runtime.InteropServices.ComTypes.FORMATETC a, out System.Runtime.InteropServices.ComTypes.FORMATETC b) { b = a; return unchecked((int)0x80004001); }
    public void SetData(ref System.Runtime.InteropServices.ComTypes.FORMATETC f, ref System.Runtime.InteropServices.ComTypes.STGMEDIUM m, bool r) { throw new NotImplementedException(); }
    public System.Runtime.InteropServices.ComTypes.IEnumFORMATETC EnumFormatEtc(System.Runtime.InteropServices.ComTypes.DATADIR d) { throw new NotImplementedException(); }
    public int DAdvise(ref System.Runtime.InteropServices.ComTypes.FORMATETC f, System.Runtime.InteropServices.ComTypes.ADVF a, System.Runtime.InteropServices.ComTypes.IAdviseSink s, out int c) { c = 0; return unchecked((int)0x80040003); }
    public void DUnadvise(int c) { throw new NotImplementedException(); }
    public int EnumDAdvise(out System.Runtime.InteropServices.ComTypes.IEnumSTATDATA e) { e = null; return unchecked((int)0x80040003); }
}

public class Src : Form {
    // the input method (Vietnamese typing) would turn the digits into VK_PROCESSKEY; this window opts out
    [DllImport("imm32.dll")] static extern IntPtr ImmAssociateContext(IntPtr h, IntPtr c);
    protected override void OnShown(EventArgs e) { base.OnShown(e); ImmAssociateContext(Box.Handle, IntPtr.Zero); ImmAssociateContext(Handle, IntPtr.Zero); }
    public static Src Start() {
        Src f = null; var ready = new ManualResetEvent(false);
        var t = new Thread(delegate() { f = new Src(); f.Shown += delegate { ready.Set(); }; Application.Run(f); });
        t.SetApartmentState(ApartmentState.STA); t.IsBackground = true; t.Start(); ready.WaitOne();
        return f;
    }
    public void Setup(bool noDrag, string[] files) { Invoke((MethodInvoker)delegate { NoDrag = noDrag; Files = files; Effect = (DragDropEffects)(-1); Box.Text = ""; }); }
    public int[] BoxPoint() { int[] r = null; Invoke((MethodInvoker)delegate { var p = Box.PointToScreen(new Point(Box.Width / 2, Box.Height / 2)); r = new int[] { p.X, p.Y }; }); return r; }
    public void Focus2() { Invoke((MethodInvoker)delegate { Activate(); ActiveControl = Box; Box.Focus(); }); }
    public string BoxText() { string r = ""; Invoke((MethodInvoker)delegate { r = Box.Text; }); return r; }
    public void ClearBox() { Invoke((MethodInvoker)delegate { Box.Text = ""; }); }
    public int StartCount() { return Starts; }
    public string EffectText() { return Effect.ToString() + " after " + Starts + " drag(s) started"; }
    public void Stop() { Invoke((MethodInvoker)delegate { Close(); }); }
    public const string Title = "Rotae drag test source";
    public string[] Files;
    public int Starts; public bool NoDrag; public bool Virt;
    public void SetVirtual(bool on) { Virt = on; }               // a rubber-band: the button goes down and moves, no file is dragged
    public DragDropEffects Effect = (DragDropEffects)(-1);
    public TextBox Box = new TextBox();
    Point down; bool armed;
    public Src() {
        Text = Title; StartPosition = FormStartPosition.Manual; TopMost = true;
        Bounds = new Rectangle(20, 20, Math.Min(1700, Screen.PrimaryScreen.Bounds.Width - 40), Math.Min(900, Screen.PrimaryScreen.Bounds.Height - 80));
        Box.Location = new Point(20, 20); Box.Width = 300; Controls.Add(Box);
        MouseDown += delegate(object s, MouseEventArgs e) { down = e.Location; armed = e.Button == MouseButtons.Left; };
        MouseUp += delegate { armed = false; };
        MouseMove += delegate(object s, MouseEventArgs e) {
            if (!armed || NoDrag) return;
            if (Math.Abs(e.X - down.X) < 4 && Math.Abs(e.Y - down.Y) < 4) return;
            armed = false; Starts++;
            if (Virt) { Effect = DoDragDrop(new VData { Name = "attachment.txt", Bytes = System.Text.Encoding.ASCII.GetBytes("virtual file body") }, DragDropEffects.Copy | DragDropEffects.Move); return; }
            var data = new DataObject(DataFormats.FileDrop, Files);
            Effect = DoDragDrop(data, DragDropEffects.Copy | DragDropEffects.Move);
        };
    }
}

public static class In {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr x);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte sc, uint f, UIntPtr x);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out POINT p);
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    const uint MOVE = 1, DOWN = 2, UP = 4, ABS = 0x8000;
    public static void Pos(int x, int y) {
        int w = GetSystemMetrics(0), h = GetSystemMetrics(1);
        mouse_event(MOVE | ABS, (int)((x + 0.5) * 65536 / w), (int)((y + 0.5) * 65536 / h), 0, UIntPtr.Zero);
    }
    public static void MoveTo(int x, int y, int step, int delay) {
        POINT p; GetCursorPos(out p);
        double dx = x - p.X, dy = y - p.Y, d = Math.Sqrt(dx * dx + dy * dy);
        int n = Math.Max(1, (int)(d / step));
        for (int i = 1; i <= n; i++) { Pos((int)(p.X + dx * i / n), (int)(p.Y + dy * i / n)); Thread.Sleep(delay); }
    }
    public static void Down() { mouse_event(DOWN, 0, 0, 0, UIntPtr.Zero); }
    public static void Up() { mouse_event(UP, 0, 0, 0, UIntPtr.Zero); }
    public static void Shift(bool on) { keybd_event(0x10, 0x2A, on ? 0u : 2u, UIntPtr.Zero); }
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint c, uint t);
    public static void Key(byte vk) { byte sc = (byte)MapVirtualKey(vk, 0); keybd_event(vk, sc, 0, UIntPtr.Zero); Thread.Sleep(30); keybd_event(vk, sc, 2, UIntPtr.Zero); }
    public static void Esc() { Key(0x1B); }
    /// A visible always-on-top window of the process that is wheel-sized (the welcome page is not on top).
    public static bool WheelVisible(uint pid) {
        bool found = false;
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            uint p; GetWindowThreadProcessId(h, out p);
            RECT r;
            if (p == pid && IsWindowVisible(h) && GetWindowRect(h, out r) && r.R - r.L >= 400 && r.B - r.T >= 400 && (GetWindowLong(h, -20) & 8) != 0) found = true;
            return true;
        }, IntPtr.Zero);
        return found;
    }
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder sb, int n);
    public static string Fg() { var sb = new System.Text.StringBuilder(120); GetWindowText(GetForegroundWindow(), sb, 120); return sb.ToString(); }
    public static int[] Cursor() { POINT p; GetCursorPos(out p); return new[] { p.X, p.Y }; }
}
'@

[In]::SetProcessDPIAware() | Out-Null
$env:ROTAE_DATA_DIR = "$work\data"
$env:ROTAE_TEST_ONLY_TITLE = [Src]::Title
$env:ROTAE_TEST_LIMIT_MS = '4000'
$app = Start-Process -FilePath $Exe -PassThru
$log = "$work\data\data\logs\rotae.log"
$results = New-Object System.Collections.ArrayList
$script:form = $null

function Fail($name, $why) { [void]$results.Add("FAIL  $name : $why"); Write-Host "FAIL  $name : $why" }
function Pass($name, $extra) { [void]$results.Add("pass  $name  $extra"); Write-Host "pass  $name  $extra" }
function LogText { if (Test-Path $log) { [IO.File]::ReadAllText($log) } else { '' } }
function Wait-For($cond, $ms) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $ms) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 25 }; return $false }
function Settle { Start-Sleep -Milliseconds 400 }

# the pages take a while to load the first time
if (-not (Wait-For { (LogText) -match 'mouse hook installed' } 60000)) { Write-Host 'the test copy did not start'; Stop-Process -Id $app.Id -Force; exit 2 }
Start-Sleep -Seconds 4

$sx = 560; $sy = 400       # where drags start (inside the test window, far from its edges)
function Reset-Form([bool]$noDrag, $files) { $script:form.SetVirtual($false); $script:form.Setup($noDrag, $files) }
$script:expectDrag = $true
function Start-Drag {
    $before = $script:form.StartCount()
    [In]::MoveTo($sx - 60, $sy, 40, 4); [In]::Shift($true); Start-Sleep -Milliseconds 60; [In]::Down(); [In]::MoveTo($sx, $sy, 3, 8); Start-Sleep -Milliseconds 80; [In]::MoveTo($sx + 14, $sy + 4, 3, 8)
    if ($script:expectDrag -and $script:form.StartCount() -eq $before) { Fail 'harness' 'the test window did not start a drag (the mouse press did not reach it)' }
}
function Starts { $script:form.EffectText() }
function End-Drag { [In]::Up(); [In]::Shift($false); Start-Sleep -Milliseconds 100 }
function Digits-Work($name) {
    # the proof: a digit typed in another window right after the wheel closed must arrive
    Start-Sleep -Milliseconds 150
    $bp = $script:form.BoxPoint()
    [In]::MoveTo($bp[0], $bp[1], 60, 2); [In]::Down(); [In]::Up(); Start-Sleep -Milliseconds 100
    $script:form.Focus2(); $script:form.ClearBox(); Start-Sleep -Milliseconds 100
    [In]::Key(0x33); [In]::Key(0x35); Start-Sleep -Milliseconds 250
    $got = $script:form.BoxText()
    Write-Host ('   foreground: [' + [In]::Fg() + '] cursor ' + ([In]::Cursor() -join ',') + ' box at ' + ($bp -join ','))
    if ($got -eq '35') { Pass "$name keys" 'digits typed right after the wheel closed arrived' } else { Fail "$name keys" "typed 3 and 5, the other window got '$got'" }
    $m = [regex]::Matches((LogText).Substring($mark), 'number keys held back: (\w+)')
    if ($m.Count -gt 0 -and $m[$m.Count - 1].Groups[1].Value -ne 'false') { Fail "$name flag" 'the program still says it holds number keys back' }
}
function Gone($name, $ms) {
    if (-not (Wait-For { -not [In]::WheelVisible($app.Id) } $ms)) { Fail $name "the wheel is still on screen after $ms ms"; return $false }
    return $true
}
function Closed-Reason($from) { $m = [regex]::Matches((LogText).Substring($from), 'closed after (\d+) ms: (\w+)'); if ($m.Count) { $m[$m.Count - 1].Groups[2].Value + ' (' + $m[$m.Count - 1].Groups[1].Value + ' ms)' } else { '' } }

$script:form = [Src]::Start(); Start-Sleep -Milliseconds 500
$files = [string[]]@("$work\files\made-up.txt", "$work\files\made-up-2.txt")

try {
    # 1. normal drag, let go far outside the wheel (inside the test window: no drop target there)
    Reset-Form $false $files; $mark = (LogText).Length
    Start-Drag
    if (-not (Wait-For { [In]::WheelVisible($app.Id) } 4000)) { Fail '1 opens' 'the wheel did not appear for a drag of files from another app' } else { Pass '1 opens' 'wheel appears for a drag from a non-Explorer window' }
    [In]::MoveTo($sx + 1000, $sy + 300, 12, 6); End-Drag
    if (Gone '1 outside' 2500) { Pass '1 outside' ("closed: " + (Closed-Reason $mark)) }
    Digits-Work '1'
    Write-Host ('   source: ' + $script:form.EffectText())
    if ((Test-Path "$work\files\made-up.txt")) { Pass '1 files' 'made-up files still there' } else { Fail '1 files' 'a file is gone' }

    # 2. let go on the wheel's middle: the drop must arrive as a copy, never a move
    Reset-Form $false $files; $mark = (LogText).Length
    Start-Drag; [void](Wait-For { [In]::WheelVisible($app.Id) } 2000)
    [In]::MoveTo($sx, $sy + 120, 6, 8); Start-Sleep -Milliseconds 150; [In]::MoveTo($sx, $sy, 6, 8); Start-Sleep -Milliseconds 150; End-Drag
    [void](Gone '2 drop' 5000)
    $eff = $script:form.EffectText()
    if ($eff -match 'Move') { Fail '2 effect' "the source was told MOVE ($eff): it may delete its files" } else { Pass '2 effect' "source was told '$eff', not a move" }
    if (Test-Path "$work\files\made-up.txt") { Pass '2 files' 'file kept after the drop' } else { Fail '2 files' 'file deleted by the drop' }
    Settle; Digits-Work '2'

    # 3. Escape while the wheel is open
    Reset-Form $false $files; $mark = (LogText).Length
    Start-Drag; [void](Wait-For { [In]::WheelVisible($app.Id) } 2000); Start-Sleep -Milliseconds 200
    [In]::Esc(); Start-Sleep -Milliseconds 200; End-Drag
    if (Gone '3 escape' 2000) { Pass '3 escape' ("closed: " + (Closed-Reason $mark)) }
    Digits-Work '3'

    # 4. a rubber-band: Shift + drag that carries no file, then let go
    $script:expectDrag = $false
    Reset-Form $true $files; $mark = (LogText).Length
    Start-Drag; Start-Sleep -Milliseconds 300; End-Drag
    if (Gone '4 no files, released' 1500) { Pass '4 no files, released' ("closed: " + (Closed-Reason $mark)) }
    # ... and one that is held for a long time
    Start-Drag; Start-Sleep -Milliseconds 100
    if (Gone '4 no files, held' 2500) { Pass '4 no files, held' ("closed: " + (Closed-Reason $mark)) }
    End-Drag; $script:expectDrag = $true; Digits-Work '4'

    # 5. held still for longer than the time limit (4 s in the test copy)
    Reset-Form $false $files; $mark = (LogText).Length
    Start-Drag; [void](Wait-For { [In]::WheelVisible($app.Id) } 2000)
    if (Gone '5 limit' 7000) { Pass '5 limit' ("closed while the button was still down: " + (Closed-Reason $mark)) }
    [In]::Esc(); End-Drag; Digits-Work '5'

    # 6. the hook misses the button going up (staged by taking the hook away in the middle of the drag)
    Reset-Form $false $files; $mark = (LogText).Length
    Start-Drag; [void](Wait-For { [In]::WheelVisible($app.Id) } 2000)
    Set-Content "$work\data\test-kill-hook" 'x'; Start-Sleep -Milliseconds 400
    End-Drag
    if (Gone '6 missed release' 3000) { Pass '6 missed release' ("closed: " + (Closed-Reason $mark)) }
    Digits-Work '6'

    # 7. the hook is gone and nobody told us: it must be put back, then a drag works again
    $mark = (LogText).Length
    [In]::MoveTo(200, 500, 30, 4); [In]::MoveTo(900, 520, 30, 8); Start-Sleep -Milliseconds 500; [In]::MoveTo(300, 600, 30, 8)
    if (Wait-For { (LogText).Substring($mark) -match 'installed again' } 6000) { Pass '7 hook back' 'noticed the silence and installed it again' } else { Fail '7 hook back' 'the hook was not put back' }
    Reset-Form $false $files; $mark = (LogText).Length
    Start-Drag
    if (Wait-For { [In]::WheelVisible($app.Id) } 2000) { Pass '7 works again' 'wheel appears after the hook came back' } else { Fail '7 works again' 'no wheel after reinstall' }
    [In]::MoveTo($sx + 1000, $sy + 300, 12, 6); End-Drag; [void](Gone '7 close' 2500)
    Digits-Work '7'

    # 8. a source that hands over bytes, not paths (a mail attachment): the wheel must get a real file
    Reset-Form $false $files; $script:form.SetVirtual($true); $mark = (LogText).Length
    Start-Drag
    if (Wait-For { [In]::WheelVisible($app.Id) } 2000) { Pass '8 opens' 'wheel appears for a drag of a virtual file' } else { Fail '8 opens' 'no wheel for a virtual file' }
    Start-Sleep -Milliseconds 600
    if ((LogText).Substring($mark) -match 'the drag carries 1 file') { Pass '8 files' 'the wheel got the attachment as a file' } else { Fail '8 files' 'the wheel never learned of the virtual file' }
    $got = @(Get-ChildItem (Join-Path $env:TEMP 'rotae-dropped') -Recurse -Filter 'attachment*.txt' -ErrorAction SilentlyContinue)
    if ($got.Count -ge 1 -and (Get-Content $got[0].FullName -Raw) -eq 'virtual file body') { Pass '8 bytes' 'the file holds exactly the bytes the source offered' } else { Fail '8 bytes' 'the written file is missing or different' }
    [In]::MoveTo($sx + 1000, $sy + 300, 12, 6); End-Drag; [void](Gone '8 close' 2500)
    Digits-Work '8'
}
finally {
    try { [In]::Shift($false); [In]::Up() } catch {}
    try { $script:form.Stop() } catch {}
    # only the copy this script started
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    # the log of the wheel is the one thing kept; the made-up files and the test copy's data go
    $keep = Join-Path $env:TEMP 'rotae-drag-test-last.txt'
    Get-Content $log -ErrorAction SilentlyContinue | Select-String 'wheel \d+' | Select-Object -Last 40 | ForEach-Object { $_.Line } | Set-Content $keep
    Write-Host "log of the wheel: $keep"
    Start-Sleep -Milliseconds 300
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
$bad = @($results | Where-Object { $_ -like 'FAIL*' }).Count
Write-Host ("{0} checks, {1} failed" -f $results.Count, $bad)
exit [int]($bad -gt 0)
