use anyhow::{anyhow, bail, Context, Result};
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};

static BIN_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Folder that holds bundled helpers (pdfium.dll, optionally ffmpeg.exe / ffprobe.exe).
pub fn set_bin_dir(p: PathBuf) {
    let _ = BIN_DIR.set(p);
}

pub fn bin_dir() -> Option<&'static Path> {
    BIN_DIR.get().map(|p| p.as_path())
}

fn exe(name: &str) -> PathBuf {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    if let Some(dir) = bin_dir() {
        let p = dir.join(&file);
        if p.exists() {
            return p;
        }
    }
    // the FFmpeg add-on (Settings › Add-ons) keeps both programs in one bin folder
    if let Some(p) = super::addons::tool_path("ffmpeg").and_then(|f| f.parent().map(|d| d.join(&file))).filter(|p| p.exists()) {
        return p;
    }
    PathBuf::from(file)
}

/// Keeps console tools from flashing a window.
#[cfg_attr(not(windows), allow(dead_code))]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn command(name: &str) -> Command {
    quiet(&exe(name))
}

/// A command for any program, without a console window popping up.
#[allow(unused_mut)]
pub fn quiet(program: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Protocols ffmpeg and ffprobe may open. A crafted media file (an HLS or concat playlist in
/// disguise) can otherwise make them fetch URLs from the network while "converting" it.
const LOCAL_ONLY: [&str; 2] = ["-protocol_whitelist", "file,pipe"];

/// `-protocol_whitelist` applies to the input after it, so it goes in front of every `-i`.
pub(crate) fn local_inputs(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 4);
    for a in args {
        if a == "-i" {
            out.extend(LOCAL_ONLY.map(String::from));
        }
        out.push(a.clone());
    }
    out
}

pub(crate) fn probe(args: &[&str], file: &Path) -> Result<String> {
    let out = command("ffprobe")
        .args(["-v", "error"])
        .args(LOCAL_ONLY)
        .args(args)
        .arg(file)
        .output()
        .with_context(|| super::addons::missing("ffmpeg", "Video and audio need the FFmpeg add-on: Settings › Add-ons"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn duration(file: &Path) -> f64 {
    probe(&["-show_entries", "format=duration", "-of", "csv=p=0"], file).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

pub fn has_audio(file: &Path) -> bool {
    probe(&["-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0"], file).map(|s| !s.is_empty()).unwrap_or(false)
}

pub fn video_size(file: &Path) -> Option<(u32, u32)> {
    let s = probe(&["-select_streams", "v:0", "-show_entries", "stream=width,height:stream_tags=rotate:stream_side_data=rotation", "-of", "json"], file).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let st = &v["streams"][0];
    let (w, h) = (st["width"].as_u64()? as u32, st["height"].as_u64()? as u32);
    // phones store portrait video sideways with a rotation flag; report the size as it plays
    let rot = st["side_data_list"]
        .as_array()
        .and_then(|l| l.iter().find_map(|d| d["rotation"].as_i64()))
        .or_else(|| st["tags"]["rotate"].as_str().and_then(|r| r.parse().ok()))
        .unwrap_or(0);
    Some(if rot.rem_euclid(180) == 90 { (h, w) } else { (w, h) })
}

/// Ends a program and everything it started (Office, Edge and LibreOffice spawn helpers).
/// macOS: the program and all its descendants, found level by level with pgrep (no /proc).
#[cfg(target_os = "macos")]
pub fn kill_tree(pid: u32) {
    let mut all = vec![pid];
    let mut i = 0;
    while i < all.len() && all.len() < 4096 {
        if let Ok(o) = Command::new("/usr/bin/pgrep").args(["-P", &all[i].to_string()]).output() {
            all.extend(String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|s| s.parse::<u32>().ok()));
        }
        i += 1;
    }
    for p in all {
        unsafe { libc::kill(p as i32, libc::SIGKILL) };
    }
}

#[cfg(windows)]
pub fn kill_tree(pid: u32) {
    let _ = quiet(Path::new("taskkill")).args(["/F", "/T", "/PID", &pid.to_string()]).output();
}

/// Linux: the program and its descendants, found through /proc parent ids.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn kill_tree(pid: u32) {
    let mut parents: Vec<(u32, u32)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Ok(p) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            // stat is "pid (comm) state ppid …"; comm may hold spaces and parentheses
            let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
            let Some(after) = stat.rfind(')').map(|i| &stat[i + 1..]) else { continue };
            if let Some(ppid) = after.split_whitespace().nth(1).and_then(|v| v.parse().ok()) {
                parents.push((p, ppid));
            }
        }
    }
    let mut tree = vec![pid];
    let mut i = 0;
    while i < tree.len() {
        let cur = tree[i];
        tree.extend(parents.iter().filter(|(_, pp)| *pp == cur).map(|(p, _)| *p));
        i += 1;
    }
    if !tree.is_empty() {
        let _ = Command::new("kill").arg("-9").args(tree.iter().map(|p| p.to_string())).output();
    }
}

/// Linux: helper programs started by Rotae, ended with it, with their start time so a process id
/// reused by another program is never killed.
#[cfg(not(windows))]
static ADOPTED: std::sync::Mutex<Vec<(u32, u64)>> = std::sync::Mutex::new(Vec::new());

/// Linux: when the process started (clock ticks since boot), from /proc/<pid>/stat.
#[cfg(not(windows))]
fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat[stat.rfind(')')? + 1..].split_whitespace().nth(19)?.parse().ok()
}

/// The job our helper programs run in. The handle is never closed: Windows closes it when this
/// process ends, which ends the job.
#[cfg(windows)]
static JOB: OnceLock<usize> = OnceLock::new();

/// Set once the app starts quitting: no new helper program may outlive it.
static QUITTING: AtomicBool = AtomicBool::new(false);

pub fn quitting() -> bool {
    QUITTING.load(Ordering::SeqCst)
}

/// Stops every helper program still running (the app is quitting).
pub fn end_all() {
    QUITTING.store(true, Ordering::SeqCst);
    #[cfg(windows)]
    if let Some(&job) = JOB.get().filter(|&&j| j != 0) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        unsafe { TerminateJobObject(job as _, 1) };
    }
    #[cfg(not(windows))]
    for (pid, at) in std::mem::take(&mut *ADOPTED.lock().unwrap_or_else(|e| e.into_inner())) {
        if started(pid) == Some(at) {
            kill_tree(pid);
        }
    }
}

/// Puts a program we started into a job that Windows ends together with Rotae, so quitting
/// the app (or a crash) never leaves ffmpeg, LibreOffice or a download running on its own.
/// Programs it starts later belong to the same job.
pub fn adopt(pid: u32) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, HANDLE},
            System::{
                JobObjects::{
                    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                },
                Threading::{OpenProcess, TerminateProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE},
            },
        };
        let job = *JOB.get_or_init(|| {
            let j = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if j.is_null() {
                return 0;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(j, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
            if ok == 0 {
                CloseHandle(j);
                return 0;
            }
            j as usize
        });
        if job == 0 {
            return;
        }
        let p = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if !p.is_null() {
            AssignProcessToJobObject(job as HANDLE, p);
            // started while the app was already quitting: the job was emptied before it existed
            if quitting() {
                TerminateProcess(p, 1);
            }
            CloseHandle(p);
        }
    }
    #[cfg(not(windows))]
    {
        // started while quitting: end it at once, otherwise remember it for end_all
        if quitting() {
            kill_tree(pid);
            return;
        }
        let mut list = ADOPTED.lock().unwrap_or_else(|e| e.into_inner());
        // finished programs drop out, so the list doesn't grow over a long session
        list.retain(|&(p, at)| started(p) == Some(at));
        if let Some(at) = started(pid) {
            list.push((pid, at));
        }
    }
}

/// Stops a program that has gone quiet for `idle` (stuck on a hidden dialog, a damaged file…).
/// `touch()` marks progress; dropping the guard stops watching. The program also ends with the app.
pub struct Watchdog {
    done: Arc<AtomicBool>,
    fired: Arc<AtomicBool>,
    last: Arc<AtomicU64>,
    start: Instant,
}

impl Watchdog {
    pub fn new(pid: u32, idle: Duration) -> Self {
        adopt(pid);
        Self::watch(pid, idle)
    }

    /// Only the time limit: the program (and whatever it opens) may keep running after the app quits.
    pub fn watch(pid: u32, idle: Duration) -> Self {
        let (done, fired, last, start) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Instant::now());
        let (d, f, l) = (done.clone(), fired.clone(), last.clone());
        std::thread::spawn(move || {
            while !d.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
                let quiet_for = (start.elapsed().as_millis() as u64).saturating_sub(l.load(Ordering::Relaxed));
                if !d.load(Ordering::Relaxed) && quiet_for > idle.as_millis() as u64 {
                    f.store(true, Ordering::Relaxed);
                    kill_tree(pid);
                    break;
                }
            }
        });
        Self { done, fired, last, start }
    }

    pub fn touch(&self) {
        self.last.store(self.start.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub fn fired(&self) -> bool {
        self.fired.load(Ordering::Relaxed)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

/// Like `Command::output`, but the program is stopped after `limit`, and when the app quits.
pub fn output_within(cmd: &mut Command, limit: Duration) -> Result<Output> {
    run_within(cmd, limit, true)
}

/// Like `output_within`, and `check` is asked four times a second what the program has done so far;
/// it answers with a reason to stop it (a bomb unpacking into the disk), which becomes the error.
pub fn output_checked(cmd: &mut Command, limit: Duration, check: impl Fn() -> Option<String> + Send + 'static) -> Result<Output> {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let pid = child.id();
    let dog = Watchdog::new(pid, limit);
    let stop = Arc::new(std::sync::Mutex::new((false, None::<String>)));
    let s2 = stop.clone();
    let poll = std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        if s2.lock().unwrap_or_else(|e| e.into_inner()).0 {
            break;
        }
        if let Some(why) = check() {
            s2.lock().unwrap_or_else(|e| e.into_inner()).1 = Some(why);
            kill_tree(pid);
            break;
        }
    });
    let out = child.wait_with_output();
    stop.lock().unwrap_or_else(|e| e.into_inner()).0 = true;
    let _ = poll.join();
    if let Some(why) = stop.lock().unwrap_or_else(|e| e.into_inner()).1.take() {
        bail!("{why}");
    }
    let out = out?;
    if dog.fired() {
        bail!("it took longer than {} and was stopped", human(limit));
    }
    Ok(out)
}

/// The same for the user's own commands: apps they open (an editor, Photoshop) stay open when
/// Rotae quits.
pub fn output_within_unowned(cmd: &mut Command, limit: Duration) -> Result<Output> {
    run_within(cmd, limit, false)
}

fn run_within(cmd: &mut Command, limit: Duration, own: bool) -> Result<Output> {
    let child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let dog = if own { Watchdog::new(child.id(), limit) } else { Watchdog::watch(child.id(), limit) };
    let out = child.wait_with_output()?;
    if dog.fired() {
        bail!("it took longer than {} and was stopped", human(limit));
    }
    Ok(out)
}

fn human(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 120 {
        format!("{} minutes", s / 60)
    } else {
        format!("{s} seconds")
    }
}

/// Runs ffmpeg with `args` (inputs and outputs included). `total` seconds drives progress.
pub fn ffmpeg(args: &[String], total: f64, progress: &dyn Fn(f32)) -> Result<()> {
    ffmpeg_in(None, args, total, progress)
}

/// Same, run from `dir` (filters like `subtitles` read relative paths more reliably).
pub fn ffmpeg_in(dir: Option<&Path>, args: &[String], total: f64, progress: &dyn Fn(f32)) -> Result<()> {
    let mut cmd = command("ffmpeg");
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    let mut child = cmd
        .args(["-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y"])
        .args(local_inputs(args))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| anyhow!(super::addons::missing("ffmpeg", "Video and audio need the FFmpeg add-on: Settings › Add-ons")))?;

    // ffmpeg reports progress twice a second; silence for minutes means it is stuck
    let dog = Watchdog::new(child.id(), Duration::from_secs(300));
    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        dog.touch();
        if let Some(v) = line.strip_prefix("out_time_us=") {
            if let (Ok(us), true) = (v.parse::<f64>(), total > 0.0) {
                progress(((us / 1e6) / total).clamp(0.0, 1.0) as f32);
            }
        }
    }
    let status = child.wait()?;
    let err = err_thread.join().unwrap_or_default();
    if dog.fired() {
        bail!("FFmpeg stopped responding for 5 minutes and was stopped");
    }
    if !status.success() {
        let last = err.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("unknown error");
        bail!("FFmpeg failed: {last}");
    }
    Ok(())
}
