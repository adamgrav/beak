//! What the app has with it beside itself: the `beak` command, and the licences of what it is made
//! with.
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use rune::Tx;

use crate::State;

const LINK: &str = "/usr/local/bin/beak";
const COMMAND: &str = "bin/beak";

/// The folder with what comes with the app, if it is built as one.
pub fn resources() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent().filter(|d| d.ends_with("Contents/MacOS"))?;
    Some(dir.with_file_name("Resources"))
}

/// What stands in the way of a link at `link` to `target`.
#[derive(Debug, PartialEq)]
enum There {
    Nothing,
    /// Another copy of Beak put it there.
    Other,
    Installed,
    /// It belongs to something else.
    Foreign,
}

fn there(link: &Path, target: &Path) -> There {
    match fs::read_link(link) {
        Ok(to) if to == target => There::Installed,
        Ok(to) if to.ends_with("Beak.app/Contents/Resources/bin/beak") => There::Other,
        Err(e) if e.kind() == ErrorKind::NotFound => There::Nothing,
        _ => There::Foreign,
    }
}

/// Whether the app is where it can stay: not on its disk image, nor in the place that macOS runs a
/// downloaded app from until it is moved.
fn stays(app: &Path) -> bool {
    !app.starts_with("/Volumes")
        && !app
            .components()
            .any(|c| c.as_os_str() == "AppTranslocation")
}

/// Links the command that is at `target` to `link`. Asks for a password if it takes one.
fn install(target: &Path, link: &Path) -> Result<String, String> {
    let place = link.display();
    if !stays(target) {
        return Err("Move Beak to the Applications folder and open it there first.".into());
    }
    let done =
        format!("Type beak and a file or folder in a terminal to open it here. It is at {place}.");
    match there(link, target) {
        There::Installed => return Ok(done),
        There::Foreign => return Err(format!("There is something else at {place} already.")),
        There::Other => {
            // If this isn't allowed, neither is what follows.
            let _ = fs::remove_file(link);
        }
        There::Nothing => {}
    }
    if std::os::unix::fs::symlink(target, link).is_ok() {
        return Ok(done);
    }
    // The folder is missing on a new Mac, and belongs to the system.
    let asked = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script \"mkdir -p /usr/local/bin && ln -sfn \" & quoted form of item 1 of argv \
             & \" \" & quoted form of item 2 of argv with prompt \"Beak wants to install its command.\" \
             with administrator privileges",
            "-e",
            "end run",
        ])
        .arg(target)
        .arg(link)
        .output()
        .map_err(|e| e.to_string())?;
    if asked.status.success() {
        return Ok(done);
    }
    let said = String::from_utf8_lossy(&asked.stderr);
    // The user pressed Cancel.
    if said.contains("(-128)") {
        return Err(String::new());
    }
    Err(said.trim().to_owned())
}

impl State {
    pub fn install_command(&mut self) {
        let Some(dir) = resources() else {
            self.notice(
                "Can\u{2019}t install the command",
                "Only the built app has it with it.".into(),
            );
            return;
        };
        self.installing
            .request((), move |()| install(&dir.join(COMMAND), Path::new(LINK)));
    }

    /// Says how that went.
    pub fn installed(&mut self, how: Result<String, String>) {
        match how {
            Ok(done) => self.notice("The beak command is installed", done),
            Err(why) if why.is_empty() => {}
            Err(why) => self.notice("Can\u{2019}t install the command", why),
        }
    }

    pub fn show_licences(&mut self, tx: &mut Tx) {
        let file = resources().map(|dir| dir.join("Licences.txt"));
        match file.filter(|f| f.is_file()) {
            Some(file) => self.open(&file.to_string_lossy(), None, true, tx),
            None => self.notice(
                "No licences here",
                "Only the built app has them with it.".into(),
            ),
        }
    }
}

/// Whether the file at `path` is a part of this app, which would not start any more if it changed.
pub fn is_part(path: &Path) -> bool {
    resources().is_some_and(|dir| path.starts_with(dir))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn links_the_command_but_replaces_nothing_else() {
        let dir = std::env::temp_dir().join(format!("beak-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (link, app) = (dir.join("beak"), "Beak.app/Contents/Resources/bin/beak");
        let (old, new) = (dir.join("old").join(app), dir.join("new").join(app));
        assert_eq!(there(&link, &new), There::Nothing);
        install(&old, &link).unwrap();
        assert_eq!(there(&link, &new), There::Other);
        install(&new, &link).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), new);
        assert_eq!(there(&link, &new), There::Installed);

        fs::remove_file(&link).unwrap();
        symlink("/usr/bin/true", &link).unwrap();
        assert!(install(&new, &link).is_err());
        fs::remove_file(&link).unwrap();
        fs::write(&link, "mine").unwrap();
        assert!(install(&new, &link).is_err());
        assert_eq!(fs::read_to_string(&link).unwrap(), "mine");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_from_where_it_stays() {
        let stays = |app: &str| stays(Path::new(app));
        assert!(stays("/Applications/Beak.app"));
        assert!(!stays("/Volumes/Beak/Beak.app"));
        assert!(!stays(
            "/private/var/folders/x/T/AppTranslocation/1/d/Beak.app"
        ));
    }
}
