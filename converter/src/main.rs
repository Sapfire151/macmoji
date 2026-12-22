mod bitmap;
mod borrow;
mod convert;
mod inspect;
mod install;
mod outline;
mod sfnt;
mod shaping;
#[cfg(test)]
mod tests;

use sfnt::{Font, Result};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
emoji-win - Apple emoji on Windows 11

  emoji-win                                 interactive menu
  emoji-win convert <input.ttf> <out.ttf> [older.ttf]
                                            make a font Windows can use, taking larger and
                                            missing pictures from an older font if given
  emoji-win install <font.ttf>              use a converted font as the Windows emoji font
  emoji-win restore                         go back to the original Windows emoji
  emoji-win diagnose <font.ttf>             list Windows compatibility problems
  emoji-win analyze <font.ttf>              show what is inside a font

Get AppleColorEmoji-Linux.ttf from https://github.com/samuelngs/apple-emoji-ttf/releases";

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // The window closes at the end when install/restore reopened itself as administrator, or when
    // the menu was started with a double click.
    let pause = args.iter().position(|a| a == "--pause").map(|i| args.remove(i)).is_some() || args.is_empty();
    let words: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or_default()).collect();
    let path = |i: usize| Path::new(&args[i]);
    let result = match words[..] {
        [] => menu(),
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["convert", _, _] => convert(path(1), path(2), None),
        ["convert", _, _, _] => convert(path(1), path(2), Some(path(3))),
        ["install", _] => install::install(path(1)),
        ["restore"] => install::restore(),
        ["diagnose", _] => load(path(1)).and_then(|f| inspect::diagnose(&f)),
        ["analyze", _] => load(path(1)).and_then(|f| inspect::analyze(&f)),
        _ => Err(format!("unknown command\n\n{USAGE}")),
    };
    if let Err(error) = &result {
        eprintln!("Error: {error}");
    }
    if pause {
        let _ = ask("Press Enter to close");
    }
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn load(path: &Path) -> Result<Font> {
    Font::parse(&read(path)?)
}

fn convert(input: &Path, output: &Path, older: Option<&Path>) -> Result<()> {
    let data = read(input)?;
    let older = older.map(read).transpose()?;
    if output.exists() && !ask(&format!("{} already exists. Overwrite? (y/N)", output.display()))?.eq_ignore_ascii_case("y") {
        return Err("cancelled, nothing was written".into());
    }
    println!("Converting {}...", input.display());
    let converted = convert::convert(&data, older.as_deref())?;
    let gaps = inspect::gaps(&Font::parse(&converted)?)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    // Write next to the target first, so a full disk cannot destroy an existing font.
    let partial = output.with_extension("ttf.partial");
    fs::write(&partial, &converted)
        .and_then(|()| fs::rename(&partial, output))
        .map_err(|e| {
            let _ = fs::remove_file(&partial);
            format!("cannot write {}: {e}", output.display())
        })?;
    println!("Saved {} ({} MB)", output.display(), converted.len() / 1_000_000);
    for gap in gaps {
        println!("Warning: {gap}");
    }
    println!("Next: emoji-win install \"{}\"", output.display());
    Ok(())
}

fn ask(question: &str) -> Result<String> {
    print!("{question}: ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
    Ok(answer.trim().trim_matches('"').to_string())
}

fn menu() -> Result<()> {
    println!("emoji-win\n\n1. Convert a font\n2. Install a converted font\n3. Restore the original Windows emoji\n4. Diagnose a font\n5. Analyze a font\n6. Exit\n");
    match ask("Choose (1-6)")?.as_str() {
        "1" => {
            let input = pick_font()?;
            let stem = input.file_stem().unwrap_or_default().to_string_lossy();
            let default = input.with_file_name(format!("{stem}ForWindows.ttf"));
            let answer = ask(&format!("Output file [{}]", default.display()))?;
            let output = if answer.is_empty() { default } else { answer.into() };
            let older = ask("Older font to take larger and missing pictures from (Enter to skip)")?;
            convert(&input, &output, (!older.is_empty()).then_some(Path::new(&older)))
        }
        "2" => install::install(&pick_font()?),
        "3" => install::restore(),
        "4" => inspect::diagnose(&load(&pick_font()?)?),
        "5" => inspect::analyze(&load(&pick_font()?)?),
        "6" => std::process::exit(0),
        other => Err(format!("\"{other}\" is not one of the choices")),
    }
}

fn pick_font() -> Result<PathBuf> {
    let mut fonts: Vec<PathBuf> = ["fonts", "."]
        .iter()
        .flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttf")))
        .collect();
    fonts.sort();
    for (i, font) in fonts.iter().enumerate() {
        println!("{}. {}", i + 1, font.display());
    }
    let answer = ask("Font number or path")?;
    let numbered = answer.parse::<usize>().ok().and_then(|n| fonts.get(n.wrapping_sub(1)).cloned());
    match numbered.unwrap_or_else(|| answer.into()) {
        path if path.as_os_str().is_empty() => Err("no font chosen".into()),
        path => Ok(path),
    }
}
