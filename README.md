# macmoji

Apple's emoji on Windows 11, in Chrome, Word and any other app that uses the Windows emoji font. Win + . opens a look-alike of the Windows emoji panel that also has the country flags and 🖕, which Microsoft leaves out.

The tool, `emoji-win`, converts an Apple emoji font into one Windows accepts and installs it. Your original Windows emoji font is never changed, and one command brings it back.

## Install

On Windows 11, open PowerShell and run:

```powershell
irm https://raw.githubusercontent.com/Sapfire151/macmoji/HEAD/install.ps1 | iex
```

This takes a few minutes. It downloads everything it needs, including a temporary copy of Rust and the two Apple fonts, then builds the tool, converts the fonts and installs the result. Accept the administrator prompt, press Enter in the window that opens, then restart Windows.

Everything temporary is deleted afterwards. Only the font and, in `%LOCALAPPDATA%\macmoji`, the emoji panel and a small tool for uninstalling stay on your PC.

## The emoji panel

Press Win + . or Win + ; as before.

- **Search:** just type. It knows the English names and the search words of Microsoft's panel, in every language installed on your PC. Chinese, Japanese and Korean input doesn't reach it, so search in English there.
- **Insert:** click an emoji, or use the arrow keys and Enter. The panel stays open until you press Esc or click somewhere else.
- **Skin tones:** right-click a hand or a person. The tone you pick is then used for all of them.
- **GIFs and clipboard history:** these are only in Microsoft's panel. Win + V still opens it.

Nothing in Windows is changed for this. The panel is a small program that starts with Windows and answers the shortcut first. For that, Windows lets it see every key you press. It only acts on Win + . and, while it is open, on what you type into it. It saves nothing but your recent emoji and skin tone, in the folder above, and never goes online.

Microsoft's panel still opens in the Start menu, in Search and in apps that run as administrator, because this one can't appear there. It also opens while you use a screen reader or a contrast theme, which this one doesn't support.

To keep the emoji but go back to Microsoft's panel, turn macmoji off under **Settings > Apps > Startup** and restart Windows.

## Uninstall

```powershell
irm https://raw.githubusercontent.com/Sapfire151/macmoji/HEAD/uninstall.ps1 | iex
```

Win + . opens Microsoft's panel again right away. Restart Windows to get the original emoji back.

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

**5. Start the emoji panel, if you want it**

```powershell
cargo build --release --manifest-path converter\Cargo.toml
.\converter\target\release\macmoji-panel.exe
```

It runs until you sign out. To start it with Windows, press Win + R, enter `shell:startup` and put a shortcut to it in the folder that opens.

To go back to the Windows emoji, run this and restart:

```powershell
.\emoji-win.bat restore
```

To go back to Microsoft's panel, delete the shortcut and end `macmoji-panel.exe` in Task Manager.

## Problems

| What you see | What to do |
| --- | --- |
| Still the old emoji | Restart Windows, not just the app. |
| Old emoji came back after a Windows update | Run the install command again. |
| Canva or another app shows different emoji | It draws its own and ignores the Windows font. Open [emoji.html](emoji.html) from this repository in your browser, copy your emoji as a picture and paste that. |
| Win + . opens Microsoft's panel, without country flags and 🖕 | In some places [that is normal](#the-emoji-panel). If it happens everywhere, run the install command again. |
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

To build standalone programs, run `cargo build --release` in the `converter` folder. `emoji-win.exe` and `macmoji-panel.exe` end up in `converter\target\release`.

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
