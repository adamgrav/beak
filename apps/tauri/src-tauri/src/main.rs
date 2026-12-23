//! The Tauri side: hands the web view the repository's changes.
use std::path::PathBuf;

use tauri::{Manager, State};

struct Repo(PathBuf);

#[tauri::command(async)]
fn snapshot(repo: State<'_, Repo>) -> Result<repo::Snapshot, String> {
    repo::snapshot(&repo.0, repo::Compare::Head).map_err(|e| e.to_string())
}

/// Scrolls the diff 120 px a frame for 300 frames, then reports the gaps between frames.
const SCROLL_TEST: &str = r"
(async () => {
  const el = document.querySelector('#diff'), gaps = [];
  let last = await new Promise(requestAnimationFrame);
  for (let i = 0; i < 300; i++) {
    el.scrollTop += 120;
    const now = await new Promise(requestAnimationFrame);
    gaps.push(now - last);
    last = now;
  }
  gaps.sort((a, b) => a - b);
  const at = (q) => gaps[Math.floor(q * (gaps.length - 1))].toFixed(1);
  const line = `scroll ms between frames: p50 ${at(0.5)} p95 ${at(0.95)} max ${at(1)} (to ${el.scrollTop} px)`;
  window.__TAURI_INTERNALS__.invoke('log', { line });
})()";

/// The page has painted its first diff.
#[tauri::command]
fn ready(window: tauri::WebviewWindow) {
    repo::report_ready();
    if std::env::var_os("VIEWER_SCROLL").is_some() {
        let _ = window.eval(SCROLL_TEST);
    }
}

#[tauri::command]
fn log(line: String) {
    println!("{line}");
}

fn main() {
    let dir = repo::dir_from_args().unwrap_or_else(|| ".".into());
    tauri::Builder::default()
        .setup(move |app| {
            app.manage(Repo(dir.clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![snapshot, ready, log])
        .run(tauri::generate_context!())
        .expect("the app starts");
}
