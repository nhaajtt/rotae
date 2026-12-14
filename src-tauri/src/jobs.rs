use crate::engines::{self, Action};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{channel, Sender},
        Mutex,
    },
};
use tauri::{AppHandle, Emitter};

struct Job {
    id: u64,
    title: String,
    paths: Vec<PathBuf>,
    action: Action,
}

#[derive(Clone, Serialize)]
struct Update<'a> {
    id: u64,
    title: &'a str,
    state: &'a str,
    done: usize,
    total: usize,
    percent: f32,
    outputs: &'a [PathBuf],
    error: Option<String>,
    note: Option<String>,
}

pub struct Queue(Mutex<Sender<Job>>);

/// A finished job as kept in the Activity list (also across restarts).
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: u64,
    /// seconds since 1970
    pub time: u64,
    pub title: String,
    pub files: Vec<String>,
    pub state: String,
    pub outputs: Vec<String>,
    pub error: Option<String>,
    pub note: Option<String>,
    /// what to run again for "Retry"; never kept when it holds a password or a signature
    pub action: Option<serde_json::Value>,
}

const KEEP: usize = 200;
static HISTORY: Mutex<Option<Vec<Record>>> = Mutex::new(None);

fn history_file(app: &AppHandle) -> Option<PathBuf> {
    crate::platform::config_dir(app).map(|d| d.join("history.json"))
}

fn with_history<T>(app: &AppHandle, f: impl FnOnce(&mut Vec<Record>) -> T) -> T {
    let mut h = HISTORY.lock().unwrap_or_else(|e| e.into_inner());
    let list = h.get_or_insert_with(|| history_file(app).map(|p| load_history(&p)).unwrap_or_default());
    f(list)
}

/// The saved Activity list. One that can't be read (cut short, edited by hand) is renamed to
/// history.broken.json rather than silently replaced by the next job's list.
fn load_history(p: &std::path::Path) -> Vec<Record> {
    let Ok(text) = std::fs::read_to_string(p) else { return Vec::new() };
    match serde_json::from_str(&text) {
        Ok(list) => list,
        Err(e) => {
            let _ = std::fs::rename(p, p.with_file_name("history.broken.json"));
            crate::log(&format!("history: unreadable ({e}), kept as history.broken.json"));
            Vec::new()
        }
    }
}

fn remember(app: &AppHandle, mut r: Record) {
    // a batch of thousands of files mustn't make the history huge to load and send to the windows
    if r.files.len() > 1000 {
        let n = r.files.len();
        let cut = format!("only the first 1000 of {n} files are kept here (Try again uses those)");
        r.note = Some(r.note.map_or(cut.clone(), |x| format!("{x}\n{cut}")));
    }
    r.files.truncate(1000);
    r.outputs.truncate(1000);
    if let Some(e) = r.error.as_mut().filter(|e| e.chars().count() > 4000) {
        *e = e.chars().take(4000).collect::<String>() + "…";
    }
    let snapshot = with_history(app, |list| {
        list.insert(0, r);
        list.truncate(KEEP);
        serde_json::to_string(list).unwrap_or_default()
    });
    if let Some(p) = history_file(app) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // a new file swapped in, so a crash mid-write doesn't lose the whole history
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, snapshot).and_then(|_| std::fs::rename(&tmp, &p)).is_err() {
            crate::log("history: could not save");
        }
    }
    let _ = app.emit("history", ());
}

#[tauri::command]
pub async fn get_history(app: AppHandle) -> Vec<Record> {
    with_history(&app, |l| l.clone())
}

#[tauri::command]
pub async fn clear_history(app: AppHandle) {
    with_history(&app, |l| l.clear());
    if let Some(p) = history_file(&app) {
        let _ = std::fs::remove_file(p);
    }
    let _ = app.emit("history", ());
}

/// Debug text of an action with passwords blanked out, for the log.
pub fn redacted(action: &Action) -> String {
    redact(&format!("{action:?}"))
}

/// Blanks the values that must never reach the log: passwords and the signature image.
pub fn redact(text: &str) -> String {
    ["password: \"", "png: \""].iter().fold(text.to_string(), |t, key| blank(&t, key))
}

fn blank(text: &str, key: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(key) {
        let start = i + key.len();
        out.push_str(&rest[..start]);
        out.push_str("•••");
        rest = &rest[start..];
        // skip to the closing quote (a quote inside the password is escaped as \")
        let mut end = 0;
        let bytes = rest.as_bytes();
        while end < bytes.len() && !(bytes[end] == b'"' && (end == 0 || bytes[end - 1] != b'\\')) {
            end += 1;
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// One worker runs jobs in order so a batch doesn't saturate every core at once.
pub fn start(app: AppHandle) -> Queue {
    let (tx, rx) = channel::<Job>();
    std::thread::spawn(move || {
        for job in rx {
            // a crash inside one engine must not take the whole queue down
            let (id, title, paths) = (job.id, job.title.clone(), job.paths.clone());
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&app, job))).is_err() {
                crate::naming::discard();
                crashed(&app, id, &title, &paths);
            }
        }
    });
    Queue(Mutex::new(tx))
}

fn crashed(app: &AppHandle, id: u64, title: &str, paths: &[PathBuf]) {
    let error = "Rotae hit an internal error on this file. Nothing was changed.".to_string();
    crate::log(&format!("job {id} panicked"));
    remember(
        app,
        Record {
            id,
            time: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            title: title.into(),
            files: paths.iter().map(|p| p.display().to_string()).collect(),
            state: "error".into(),
            outputs: vec![],
            error: Some(error.clone()),
            note: None,
            action: None,
        },
    );
    let _ = app.emit("job", Update { id, title, state: "error", done: 0, total: paths.len().max(1), percent: 1.0, outputs: &[], error: Some(error), note: None });
}

fn run(app: &AppHandle, job: Job) {
    // Merge is one unit of work; everything else runs once per file.
    let units: Vec<Vec<PathBuf>> = if engines::is_group(&job.action) { vec![job.paths.clone()] } else { job.paths.iter().map(|p| vec![p.clone()]).collect() };
    let total = units.len();
    let mut outputs = Vec::new();
    let mut errors = Vec::new();
    let emit = |state: &str, done: usize, percent: f32, outputs: &[PathBuf], error: Option<String>, note: Option<String>| {
        let _ = app.emit("job", Update { id: job.id, title: &job.title, state, done, total, percent, outputs, error, note });
    };
    emit("running", 0, 0.0, &[], None, None);
    engines::take_notes();
    for (i, unit) in units.iter().enumerate() {
        // quitting: the rest of the batch isn't started
        if engines::tools::quitting() {
            break;
        }
        let progress = |p: f32| emit("running", i, (i as f32 + p) / total as f32, &[], None, None);
        crate::naming::begin();
        match engines::run(unit, &job.action, &progress) {
            Ok(out) => {
                crate::naming::finish();
                outputs.extend(out)
            }
            Err(e) => {
                crate::naming::discard();
                let name = unit[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                errors.push(if total > 1 { format!("{name}: {e}") } else { e.to_string() });
            }
        }
    }
    let done = total - errors.len();
    let error = (!errors.is_empty()).then(|| errors.join("\n"));
    crate::log(&format!("job {} done: {outputs:?} errors: {errors:?}", job.id));
    crate::watch::made(&outputs);
    let notes = engines::take_notes();
    let note = (!notes.is_empty()).then(|| notes.join("\n"));
    let state = if done == 0 { "error" } else { "done" };
    remember(
        app,
        Record {
            id: job.id,
            time: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            title: job.title.clone(),
            files: job.paths.iter().map(|p| p.display().to_string()).collect(),
            state: if errors.is_empty() {
                state.into()
            } else if done > 0 {
                "partial".into()
            } else {
                "error".into()
            },
            outputs: outputs.iter().map(|p| p.display().to_string()).collect(),
            error: error.clone(),
            note: note.clone(),
            action: Some(&job.action).filter(|a| !redacted(a).contains("•••")).and_then(|a| serde_json::to_value(a).ok()),
        },
    );
    emit(state, done, 1.0, &outputs, error, note);
}

#[tauri::command]
pub async fn run_action(app: AppHandle, window: tauri::WebviewWindow, paths: Vec<String>, action: Action, title: String) -> Result<u64, String> {
    if !allowed_from(window.label(), &action) {
        crate::log(&format!("run_action: {} may not run {}", window.label(), redacted(&action)));
        return Err("not allowed from this window".into());
    }
    crate::log(&format!("run_action {} on {paths:?}", redacted(&action)));
    queue(&app, paths.into_iter().map(PathBuf::from).collect(), action, title)
}

/// Adds a job to the queue and shows the toast.
pub fn queue(app: &AppHandle, paths: Vec<PathBuf>, action: Action, title: String) -> Result<u64, String> {
    use tauri::Manager;
    // ids keep growing across restarts so the Activity list never mixes two jobs up
    static ID: AtomicU64 = AtomicU64::new(0);
    let _ =
        ID.compare_exchange(0, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(1), Ordering::SeqCst, Ordering::SeqCst);
    // folders only make sense for zip and copy-path
    let folders_ok = matches!(action, Action::Zip | Action::CopyPath | Action::CopyPathAs { .. });
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file() || (folders_ok && p.is_dir())).collect();
    if paths.is_empty() {
        return Err("no files".into());
    }
    let id = ID.fetch_add(1, Ordering::Relaxed);
    crate::windows::show_toast(app);
    app.state::<Queue>().0.lock().unwrap_or_else(|e| e.into_inner()).send(Job { id, title, paths, action }).map_err(|e| e.to_string())?;
    Ok(id)
}

/// An editor window only saves its own edits; it never needs to run anything else (a shell
/// command, shredding), so it can't ask for them either.
fn allowed_from(label: &str, action: &Action) -> bool {
    !label.starts_with("editor-")
        || matches!(action, Action::Crop { .. } | Action::AddBg { .. } | Action::Redact { .. } | Action::Trim { .. } | Action::Pages { .. } | Action::Stamp { .. })
}

/// "Undo" in the toast: moves a finished job's results to the Recycle Bin. Only files that a job
/// recorded as its own output are accepted, so a window can't ask for any other file to go.
#[tauri::command]
pub async fn trash(app: AppHandle, paths: Vec<String>) -> Result<(), String> {
    let ours = with_history(&app, |list| own_outputs(list, &paths));
    if ours.len() != paths.len() {
        crate::log(&format!("trash: refused {} path(s) that no job made", paths.len() - ours.len()));
        return Err("only files Rotae made can be undone".into());
    }
    crate::shell::trash(ours).await
}

/// The requested paths that some recorded job lists among its outputs.
fn own_outputs(list: &[Record], paths: &[String]) -> Vec<String> {
    let same = |a: &str, b: &str| if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b };
    paths.iter().filter(|p| list.iter().any(|r| r.outputs.iter().any(|o| same(o, p)))).cloned().collect()
}

/// Opens File Explorer with the file selected.
#[tauri::command]
pub async fn reveal(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    if !p.exists() {
        return Err("file not found".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // raw_arg keeps the quotes Explorer expects around paths with spaces
        std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg("-R").arg(&p).spawn().map_err(|e| e.to_string())?;
    #[cfg(all(unix, not(target_os = "macos")))]
    crate::platform::reveal(&p).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn passwords_never_reach_the_log() {
        let s = super::redact(r#"Protect { password: "Secr\"et-1" } and Decrypt { password: "abc" } Stamp { page: 0, png: "data:image/png;base64,iVBORw0K" }"#);
        assert!(!s.contains("Secr") && !s.contains("abc") && !s.contains("iVBOR"), "{s}");
        assert_eq!(s.matches("•••").count(), 3);
    }

    /// What 1.4.1 left in history.json: every record is still there after the upgrade, including the one
    /// of a removed action (it can be read, it just cannot be retried).
    #[test]
    fn history_written_by_1_4_1_loads_whole() {
        let d = std::env::temp_dir().join(format!("rotae-test-upgrade-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("history.json");
        let old = r#"[
          {"id":3,"time":1797000000,"title":"Compressing","files":["C:\\a.png"],"state":"done","outputs":["C:\\a (Compressed).png"],"error":null,"note":null,"action":{"op":"compress","level":"medium"}},
          {"id":2,"time":1796990000,"title":"Summarizing","files":["C:\\a.txt"],"state":"done","outputs":[],"error":null,"note":"cloud","action":{"op":"ask_claude","mode":"summarize"}},
          {"id":1,"time":1796980000,"title":"Shredding","files":["C:\\old.bin"],"state":"failed","outputs":[],"error":"in use","note":null,"action":null,"field_from_the_future":1}
        ]"#;
        std::fs::write(&p, old).unwrap();
        let list = super::load_history(&p);
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(list[0].action.as_ref().unwrap()["op"], "compress");
        assert!(p.exists() && !d.join("history.broken.json").exists(), "nothing moved aside");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn unreadable_history_is_kept_aside() {
        let d = std::env::temp_dir().join(format!("rotae-test-history-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("history.json");
        std::fs::write(&p, "[{\"id\":1,").unwrap();
        assert!(super::load_history(&p).is_empty());
        assert!(!p.exists() && d.join("history.broken.json").exists());
        std::fs::write(&p, "[]").unwrap();
        assert!(super::load_history(&p).is_empty() && p.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn editor_windows_only_save_edits() {
        let a = |j: &str| serde_json::from_str::<super::Action>(j).unwrap();
        assert!(super::allowed_from("editor-3", &a(r#"{"op":"crop","rect":[0,0,10,10]}"#)));
        assert!(!super::allowed_from("editor-3", &a(r#"{"op":"custom","command":"calc"}"#)));
        assert!(!super::allowed_from("editor-0", &a(r#"{"op":"shred"}"#)));
        assert!(super::allowed_from("overlay", &a(r#"{"op":"custom","command":"echo"}"#)));
        assert!(super::allowed_from("toast", &a(r#"{"op":"shred"}"#)));
    }

    #[test]
    fn undo_only_takes_a_jobs_own_outputs() {
        let rec = |outs: &[&str]| super::Record {
            id: 1,
            time: 0,
            title: String::new(),
            files: vec![],
            state: "done".into(),
            outputs: outs.iter().map(|s| s.to_string()).collect(),
            error: None,
            note: None,
            action: None,
        };
        let list = vec![rec(&[r"C:\a\x Smaller.pdf"]), rec(&[r"C:\a\y.png", r"C:\a\z.png"])];
        let ask = |p: &[&str]| super::own_outputs(&list, &p.iter().map(|s| s.to_string()).collect::<Vec<_>>()).len();
        assert_eq!(ask(&[r"C:\a\y.png", r"C:\a\z.png"]), 2);
        assert_eq!(ask(&[r"C:\a\y.png", r"C:\Users\me\thesis.docx"]), 1);
        assert_eq!(ask(&[r"C:\Windows\System32"]), 0);
    }

    /// tests/unit/golden/actions.json is every action the wheel and hub can send (kept in step by
    /// the JS tests); each one must still parse, or that menu entry would fail with a bare error.
    #[test]
    fn every_action_the_ui_sends_parses() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/unit/golden/actions.json");
        let list: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(&file).expect("tests/unit/golden/actions.json")).unwrap();
        assert!(list.len() > 40);
        let bad: Vec<String> = list.iter().filter_map(|a| serde_json::from_value::<super::Action>(a.clone()).err().map(|e| format!("{a}: {e}"))).collect();
        assert!(bad.is_empty(), "actions the backend can't read:\n{}", bad.join("\n"));
    }
}
