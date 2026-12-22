# macmoji

Apple's emoji on Windows 11, in Chrome, Word and any other app that uses the Windows emoji font.

The tool, `emoji-win`, converts an Apple emoji font into one Windows accepts and installs it. Your original Windows emoji font is never changed, and one command brings it back.

## Install

On Windows 11, open PowerShell and run:

```powershell
irm https://raw.githubusercontent.com/Sapfire151/macmoji/HEAD/install.ps1 | iex
```

This takes a few minutes. It downloads everything it needs, including a temporary copy of Rust and the two Apple fonts, then builds the tool, converts the fonts and installs the result. Accept the administrator prompt, press Enter in the window that opens, then restart Windows.

Everything temporary is deleted afterwards. Only the font and a small tool for uninstalling, in `%LOCALAPPDATA%\macmoji`, stay on your PC.

## Uninstall

```powershell
irm https://raw.githubusercontent.com/Sapfire151/macmoji/HEAD/uninstall.ps1 | iex
```

Then restart Windows to get the original emoji back.

## Install by hand

You need Windows 11, [Git](https://git-scm.com) and [Rust](https://rustup.rs) 1.88 or newer.

**1. Get the code**

```powershell
git clone https://github.com/Sapfire151/macmoji.git
cd macmoji
```

**2. Download two fonts into the `fonts` folder**

- [AppleColorEmoji-Linux.ttf](https://github.com/samuelngs/apple-emoji-ttf/releases/latest/download/AppleColorEmoji-Linux.ttf) (about 116 MB) has the newest emoji.
- [AppleColorEmoji.ttf](https://github.com/samuelngs/apple-emoji-ttf/releases/download/v18.4/AppleColorEmoji.ttf) (43 MB) is older, but its pictures are larger and it has ♀️, ♂️ and ⚕️, which the newer font lacks.

**3. Combine and convert them**

```powershell
.\emoji-win.bat convert fonts\AppleColorEmoji-Linux.ttf fonts\AppleColorEmojiForWindows.ttf fonts\AppleColorEmoji.ttf
```

The first run also builds the tool, which takes a minute or two.

**4. Install the result**

```powershell
.\emoji-win.bat install fonts\AppleColorEmojiForWindows.ttf
```

Accept the administrator prompt, then restart Windows.

To go back to the Windows emoji, run this and restart:

```powershell
.\emoji-win.bat restore
```

## Problems

| What you see | What to do |
| --- | --- |
| Still the old emoji | Restart Windows, not just the app. |
| Old emoji came back after a Windows update | Run the install command again. |
| One app shows different emoji | Some apps bring their own emoji and ignore the Windows font. |
| Boxes instead of new emoji | The font is older than those emoji. Run the install command again to get the newest one. |
| Boxes instead of every emoji, or missing digits, in some desktop apps | An older version made the font. Run the install command again, or convert and install again as in steps 3 and 4. |
| ♀️, ♂️ or ⚕️ is blank, or large emoji look soft | Run the install command again, or convert with both fonts as in step 3. |

About 180 emoji still look softer at large sizes, because the older font lacks them or draws them differently.

## Commands

Run these as `.\emoji-win.bat <command>`. Without a command, you get a menu.

| Command | What it does |
| --- | --- |
| `convert <input> <output> [older]` | Makes a font Windows can use. Takes missing and larger pictures from `older`, if given. |
| `install <font>` | Makes a converted font the Windows emoji font. |
| `restore` | Goes back to the original Windows emoji. |
| `diagnose <font>` | Lists what would stop a font from working on Windows. |
| `analyze <font>` | Shows what is inside a font. |

To build a standalone `emoji-win.exe`, run `cargo build --release` in the `converter` folder. The program ends up in `converter\target\release`.

`convert`, `diagnose` and `analyze` are also meant to work on macOS and Linux, through `./emoji-win.sh`. Other emoji fonts that store their pictures the same way (CBDT), such as Noto Color Emoji, should convert too, but only Apple's have been tested.

## How it works

**Converting** fixes what makes Apple's font fail on Windows:

- **Outlines:** Windows' older text system (GDI) refuses fonts without them, which hid the emoji from Office and other apps. They are traced from the pictures.
- **Text:** GDI apps also show every emoji as a box if the font has no letter "b", and Apple's digits are blank. Simple shapes for "b", the digits, # and * are added.
- **Small sizes:** eight smooth sizes from 12 to 64 px are added, because Windows shrinks large pictures badly.
- **Combined emoji:** flags, skin tones and families rely on Apple rules (`morx`) that Windows ignores. They are rewritten as `GSUB` rules.
- **Direction:** the newer font draws 🚶‍➡️ and other right-facing emoji facing left. They are turned around.
- **Spacing:** line height, size and position match Segoe UI Emoji, so emoji don't overlap or get cut off.

**Installing** copies the font to `C:\Windows\Fonts` under its own name and points one registry value at it, `Segoe UI Emoji (TrueType)`. `seguiemj.ttf` stays as it is.

Version 1.x did overwrite `seguiemj.ttf`. If you used it, `restore` asks Windows to repair that file, and otherwise uses the backup in `C:\FontBackup`.

## Development

```powershell
cd converter
cargo test
```

## Credits and license

macmoji is a fork of [emoji-win](https://github.com/jjjuk/emoji-win) by [@jjjuk](https://github.com/jjjuk). The Apple fonts come from [apple-emoji-ttf](https://github.com/samuelngs/apple-emoji-ttf) by [@samuelngs](https://github.com/samuelngs).

The code is under the [MIT license](LICENSE). The fonts are not: Apple Color Emoji belongs to Apple, and Segoe UI Emoji to Microsoft. Only convert fonts you have the right to use, and don't share the result.
