//! Installs a converted font by pointing the "Segoe UI Emoji" registry entry at it.
//!
//! seguiemj.ttf itself is never touched: Windows protects and locks it, and leaving it alone means
//! there is nothing to back up and `restore` cannot lose it.

use crate::inspect::problems;
use crate::sfnt::{Font, Result};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs};

const FONTS_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
const FONT_VALUE: &str = "Segoe UI Emoji (TrueType)";
const ORIGINAL: &str = "seguiemj.ttf";
/// Name for a 1.x backup that `restore` had to bring back itself.
const RESTORED: &str = "seguiemj-original.ttf";
const PREFIX: &str = "emoji-win-";
/// Where emoji-win 1.x kept the original font that it replaced.
const LEGACY_BACKUP: &str = r"C:\FontBackup\seguiemj_original.ttf";

fn windows_dir() -> PathBuf {
    env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

fn system_tool(name: &str) -> Command {
    Command::new(windows_dir().join("System32").join(name))
}

fn succeeds(command: &mut Command) -> bool {
    command.stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Runs this command again as administrator if needed. Returns true if that already did the work.
fn elevate(action: &str, font: Option<&Path>) -> Result<bool> {
    // Only administrators can read another account's registry hive.
    if succeeds(system_tool("reg.exe").args(["query", r"HKU\S-1-5-19"])) {
        return Ok(false);
    }
    println!("Requesting administrator rights...");
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    // Paths travel as environment variables so that PowerShell never parses them.
    let script = "$a = $env:EMOJI_WIN_ACTION + ' --pause'; \
                  if ($env:EMOJI_WIN_FONT) { $a += ' \"' + $env:EMOJI_WIN_FONT + '\"' }; \
                  try { exit (Start-Process -FilePath $env:EMOJI_WIN_EXE -ArgumentList $a -Verb RunAs -Wait -PassThru -ErrorAction Stop).ExitCode } \
                  catch { exit 1 }";
    let status = system_tool(r"WindowsPowerShell\v1.0\powershell.exe")
        .args(["-NoProfile", "-Command", script])
        .env("EMOJI_WIN_EXE", exe)
        .env("EMOJI_WIN_ACTION", action)
        .env("EMOJI_WIN_FONT", font.unwrap_or(Path::new("")))
        .status()
        .map_err(|e| format!("cannot start PowerShell: {e}"))?;
    if status.success() {
        Ok(true)
    } else {
        Err(format!("{action} did not finish: administrator rights were refused, or the elevated window reported an error"))
    }
}

fn register(file_name: &str) -> Result<()> {
    let args = ["add", FONTS_KEY, "/v", FONT_VALUE, "/t", "REG_SZ", "/d", file_name, "/f"];
    if succeeds(system_tool("reg.exe").args(args)) {
        Ok(())
    } else {
        Err("cannot update the font registry".into())
    }
}

/// Deletes fonts from earlier installs. Those still in use stay until the next install or restore.
fn remove_installed_fonts(fonts: &Path, keep: Option<&str>) {
    for entry in fs::read_dir(fonts).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(PREFIX) && name.ends_with(".ttf") && Some(name.as_str()) != keep {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Windows rebuilds the cache on demand; files that are in use are skipped.
fn clear_font_cache() {
    succeeds(system_tool("net.exe").args(["stop", "FontCache"]));
    let cache = windows_dir().join(r"ServiceProfiles\LocalService\AppData\Local\FontCache");
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let _ = fs::remove_file(entry.path());
    }
    succeeds(system_tool("net.exe").args(["start", "FontCache"]));
}

pub fn install(path: &Path) -> Result<()> {
    if !cfg!(windows) {
        return Err("installing only works on Windows".into());
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let data = fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let problems = problems(&Font::parse(&data)?)?;
    if !problems.is_empty() {
        return Err(format!("this font would not work on Windows; run `emoji-win convert` first:\n- {}", problems.join("\n- ")));
    }
    if elevate("install", Some(&path))? {
        return Ok(());
    }

    // A new name per font: the one installed now is locked by running apps.
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    let name = format!("{PREFIX}{:016x}.ttf", hasher.finish());
    let fonts = windows_dir().join("Fonts");
    let target = fonts.join(&name);
    if fs::metadata(&target).map_or(true, |m| m.len() != data.len() as u64) {
        fs::write(&target, &data).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    }
    if let Err(error) = register(&name) {
        let _ = fs::remove_file(&target);
        return Err(error);
    }
    remove_installed_fonts(&fonts, Some(&name));
    clear_font_cache();
    println!("Installed. Restart Windows to see the new emoji everywhere.");
    println!("The original {ORIGINAL} was not changed; `emoji-win restore` switches back to it.");
    Ok(())
}

fn use_backup(target: &Path) -> Result<()> {
    let fail = |e: String| format!("Windows could not repair {ORIGINAL}, and the backup {LEGACY_BACKUP} is not usable: {e}");
    let data = fs::read(LEGACY_BACKUP).map_err(|e| fail(e.to_string()))?;
    // 1.x could back up its own converted font; only Microsoft's has vector colours.
    Font::parse(&data).and_then(|f| f.table(b"COLR", 1).map(|_| ())).map_err(fail)?;
    fs::write(target, data).map_err(|e| format!("cannot write {}: {e}", target.display()))
}

pub fn restore() -> Result<()> {
    if !cfg!(windows) {
        return Err("restoring only works on Windows".into());
    }
    if elevate("restore", None)? {
        return Ok(());
    }
    let fonts = windows_dir().join("Fonts");
    let original = fonts.join(ORIGINAL);
    let size = |path: &Path| fs::metadata(path).ok().map(|m| m.len());
    let backup = size(Path::new(LEGACY_BACKUP));
    let mut name = ORIGINAL;
    // emoji-win 1.x overwrote the original; Windows normally keeps a copy it can repair it from.
    if size(&original).is_none() || backup.is_some_and(|len| Some(len) != size(&original)) {
        println!("{ORIGINAL} was replaced or is missing; asking Windows to repair it...");
        let scan = format!("/scanfile={}", original.display());
        if !system_tool("sfc.exe").arg(scan).status().is_ok_and(|s| s.success()) {
            // The replaced file may be locked, so register the 1.x backup under its own name.
            use_backup(&fonts.join(RESTORED))?;
            name = RESTORED;
        }
    }
    register(name)?;
    remove_installed_fonts(&fonts, None);
    clear_font_cache();
    println!("Restored. Restart Windows to see the original emoji everywhere.");
    Ok(())
}
