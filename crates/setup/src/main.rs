//! The installer. `mapmaker-setup --pack <file>` writes a copy of itself with the programs inside.
//! Run without options, that copy installs them for the current user. It never touches maps.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, process::ExitCode};

const NAME: &str = "Fantasy Map Maker";
const EDITOR: &str = "Fantasy Map Maker.exe";
const UNINSTALL: &str = "Uninstall.exe";
/// The programs, by their name as built and as installed.
const PROGRAMS: [(&str, &str); 2] = [("mapmaker-editor.exe", EDITOR), ("mapmaker.exe", "mapmaker.exe")];
/// Marks a file that has programs inside. The place where they start comes just before it.
const MARK: &[u8; 8] = b"MAPSETUP";

type Outcome<T> = Result<T, String>;

fn whats_wrong<E: std::fmt::Display>(doing: &str, path: &Path) -> impl Fn(E) -> String {
    let what = format!("Could not {doing} {}", path.display());
    move |e| format!("{what}: {e}")
}

fn pack(out: &Path) -> Outcome<()> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut all = own_part(&fs::read(&me).map_err(whats_wrong("read", &me))?).to_vec();
    let start = all.len() as u64;
    for (built, name) in PROGRAMS {
        let from = me.with_file_name(built);
        let data = fs::read(&from).map_err(whats_wrong("read", &from))?;
        let mut small = DeflateEncoder::new(vec![], Compression::best());
        small.write_all(&data).map_err(|e| e.to_string())?;
        let small = small.finish().map_err(|e| e.to_string())?;
        all.extend((name.len() as u64).to_le_bytes());
        all.extend(name.as_bytes());
        all.extend((data.len() as u64).to_le_bytes());
        all.extend((small.len() as u64).to_le_bytes());
        all.extend(small);
    }
    all.extend(start.to_le_bytes());
    all.extend(MARK);
    fs::create_dir_all(out.parent().unwrap_or(Path::new("."))).map_err(whats_wrong("write", out))?;
    fs::write(out, all).map_err(whats_wrong("write", out))
}

/// Where the programs start in a packed installer.
fn start(all: &[u8]) -> Option<usize> {
    let rest = all.strip_suffix(MARK)?;
    let at = u64::from_le_bytes(*rest.last_chunk()?) as usize;
    (at <= rest.len() - 8).then_some(at)
}

/// The installer without the programs in it.
fn own_part(all: &[u8]) -> &[u8] {
    &all[..start(all).unwrap_or(all.len())]
}

fn unpack(all: &[u8]) -> Outcome<Vec<(String, Vec<u8>)>> {
    let at = start(all).ok_or("This file has no programs in it. Make an installer with --pack.")?;
    let mut rest = &all[at..all.len() - 16];
    let mut files = vec![];
    let damaged = || "This installer is damaged. Copy or build it again.".to_owned();
    while !rest.is_empty() {
        let mut take = |n: Option<usize>| -> Outcome<&[u8]> {
            let (part, after) = n.and_then(|n| rest.split_at_checked(n)).ok_or_else(damaged)?;
            rest = after;
            Ok(part)
        };
        let number = |b: &[u8]| b.try_into().map(u64::from_le_bytes).ok().and_then(|n| usize::try_from(n).ok());
        let length = number(take(Some(8))?);
        let name = String::from_utf8(take(length)?.to_vec()).map_err(|_| damaged())?;
        let size = number(take(Some(8))?).ok_or_else(damaged)?;
        let length = number(take(Some(8))?);
        let mut data = vec![];
        DeflateDecoder::new(take(length)?).read_to_end(&mut data).map_err(|_| damaged())?;
        if data.len() != size || !PROGRAMS.iter().any(|p| p.1 == name) {
            return Err(damaged());
        }
        files.push((name, data));
    }
    Ok(files)
}

fn install(folder: &Path, register: bool) -> Outcome<()> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let all = fs::read(&me).map_err(whats_wrong("read", &me))?;
    let mut files = unpack(&all)?;
    files.push((UNINSTALL.into(), own_part(&all).to_vec()));
    fs::create_dir_all(folder).map_err(whats_wrong("make the folder", folder))?;
    // Everything is written beside the old files first, so a full disk can't leave half a program.
    for (name, data) in &files {
        let new = folder.join(format!("{name}.new"));
        fs::write(&new, data).map_err(whats_wrong("write", &new))?;
    }
    for (name, _) in &files {
        let to = folder.join(name);
        fs::rename(folder.join(format!("{name}.new")), &to).map_err(|e| {
            files.iter().for_each(|(n, _)| drop(fs::remove_file(folder.join(format!("{n}.new")))));
            format!("Could not replace {}. Close {NAME} and any agent that uses it, then try again. ({e})", to.display())
        })?;
    }
    if register {
        let kilobytes = files.iter().map(|f| f.1.len() as u64).sum::<u64>() / 1024;
        windows::register(folder, kilobytes as u32)?;
    }
    Ok(())
}

/// Removes only what the installer put there.
fn uninstall(folder: &Path, register: bool) -> Outcome<()> {
    for (_, name) in PROGRAMS {
        let file = folder.join(name);
        if file.exists() {
            fs::remove_file(&file).map_err(|e| format!("Could not remove {}. Close {NAME} and any agent that uses it, then try again. ({e})", file.display()))?;
        }
    }
    if register {
        windows::unregister()?;
    }
    // A running program can't delete itself, but it can be moved to the folder for temporary files.
    let me = folder.join(UNINSTALL);
    let away = std::env::temp_dir().join(format!("mapmaker-uninstall-{}.exe", std::process::id()));
    if fs::rename(&me, &away).is_ok() {
        let _ = fs::remove_dir(folder); // Only works when nothing else is in it.
    } else if fs::copy(&me, &away).is_ok() {
        // On another drive it can't be moved, so a copy removes it once this one has closed.
        let _ = std::process::Command::new(&away).arg("--finish").arg(folder).current_dir(std::env::temp_dir()).spawn();
    }
    Ok(())
}

/// Removes the uninstaller itself, after it has closed.
fn finish(folder: &Path) {
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let me = folder.join(UNINSTALL);
        if !me.exists() || fs::remove_file(&me).is_ok() {
            let _ = fs::remove_dir(folder);
            return;
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{EDITOR, NAME, Outcome, UNINSTALL};
    use std::{fs, path::{Path, PathBuf}};
    use windows::{Win32::{System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile}, UI::Shell::{IShellLinkW, ShellLink}}, core::{HSTRING, Interface}};
    use windows_registry::CURRENT_USER;

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\FantasyMapMaker";

    fn shortcut() -> Outcome<PathBuf> {
        let menu = dirs::config_dir().ok_or("The Start menu folder was not found")?;
        Ok(menu.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{NAME}.lnk")))
    }

    fn make_shortcut(folder: &Path, to: &Path) -> windows::core::Result<()> {
        let program = folder.join(EDITOR);
        // SAFETY: plain calls to the shell on this thread, which stays alive until they return.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(program.as_path()))?;
            link.SetWorkingDirectory(&HSTRING::from(folder))?;
            link.SetDescription(&HSTRING::from("Make fantasy maps"))?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(to), true)
        }
    }

    #[test]
    fn a_shortcut_can_be_made() {
        let to = std::env::temp_dir().join(format!("mapmaker-test-{}.lnk", std::process::id()));
        make_shortcut(&std::env::temp_dir(), &to).unwrap();
        assert!(fs::read(&to).unwrap().starts_with(&[0x4c, 0, 0, 0]));
        fs::remove_file(to).unwrap();
    }

    pub fn register(folder: &Path, kilobytes: u32) -> Outcome<()> {
        let link = shortcut()?;
        make_shortcut(folder, &link).map_err(|e| format!("The programs are installed, but the Start menu shortcut failed: {e}"))?;
        let write = || -> windows_registry::Result<()> {
            let key = CURRENT_USER.create(KEY)?;
            let quoted = |options: &str| format!("\"{}\"{options}", folder.join(UNINSTALL).display());
            key.set_string("DisplayName", NAME)?;
            key.set_string("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
            key.set_string("DisplayIcon", folder.join(EDITOR).display().to_string())?;
            key.set_string("InstallLocation", folder.display().to_string())?;
            key.set_string("UninstallString", quoted(" --uninstall"))?;
            key.set_string("QuietUninstallString", quoted(" --uninstall --quiet"))?;
            key.set_u32("EstimatedSize", kilobytes)?;
            key.set_u32("NoModify", 1)?;
            key.set_u32("NoRepair", 1)
        };
        write().map_err(|e| format!("The programs are installed, but Windows' list of apps could not be changed: {e}"))
    }

    pub fn unregister() -> Outcome<()> {
        let link = shortcut()?;
        if link.exists() {
            fs::remove_file(&link).map_err(super::whats_wrong("remove", &link))?;
        }
        if CURRENT_USER.open(KEY).is_ok() {
            CURRENT_USER.remove_tree(KEY).map_err(|e| format!("Could not remove {NAME} from Windows' list of apps: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod windows {
    use std::path::Path;

    pub fn register(_: &Path, _: u32) -> super::Outcome<()> {
        Err("Installing works on Windows only".into())
    }

    pub fn unregister() -> super::Outcome<()> {
        Ok(())
    }
}

fn ask(text: &str) -> bool {
    MessageDialog::new().set_title(NAME).set_description(text).set_buttons(MessageButtons::YesNo).show() == MessageDialogResult::Yes
}

fn run() -> Outcome<()> {
    let (mut quiet, mut remove, mut register, mut folder) = (false, false, true, None);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--pack") => return pack(&PathBuf::from(args.next().ok_or("Name the file to write after --pack")?)),
            Some("--finish") => {
                finish(&PathBuf::from(args.next().ok_or("Name a folder after --finish")?));
                return Ok(());
            }
            Some("--to") => folder = Some(PathBuf::from(args.next().ok_or("Name a folder after --to")?)),
            Some("--files-only") => register = false,
            Some("--uninstall") => remove = true,
            Some("--quiet") => quiet = true,
            _ => return Err(format!("Unknown option {}. Options: --to FOLDER, --files-only, --quiet, --uninstall", a.display())),
        }
    }
    if remove {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let folder = me.parent().filter(|_| me.file_name().is_some_and(|n| n == UNINSTALL)).ok_or("Use Uninstall.exe in the installed folder")?;
        if !quiet && !ask(&format!("Remove {NAME} from this computer?\n\nYour maps and pictures stay where they are.")) {
            return Ok(());
        }
        uninstall(folder, register)?;
        if !quiet {
            MessageDialog::new().set_title(NAME).set_description(format!("{NAME} was removed.")).show();
        }
        return Ok(());
    }
    let folder = match folder {
        Some(f) => std::path::absolute(f).map_err(|e| e.to_string())?,
        None => dirs::data_local_dir().ok_or("The folder for programs was not found")?.join("Programs").join(NAME),
    };
    if !quiet && !ask(&format!("Install {NAME} for you, in this folder?\n\n{}\n\nNew maps are kept in Fantasy Maps in your Documents.", folder.display())) {
        return Ok(());
    }
    install(&folder, register)?;
    if !quiet && ask(&format!("{NAME} is installed. You can find it in the Start menu.\n\nOpen it now?")) {
        let program = folder.join(EDITOR);
        std::process::Command::new(&program).current_dir(&folder).spawn().map_err(whats_wrong("open", &program))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let Err(e) = run() else { return ExitCode::SUCCESS };
    eprintln!("{e}");
    if !std::env::args().any(|a| a == "--quiet" || a == "--pack") {
        MessageDialog::new().set_level(MessageLevel::Error).set_title(NAME).set_description(e).show();
    }
    ExitCode::FAILURE
}
