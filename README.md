# emoji-win

Use Apple's emoji on Windows 11. `emoji-win` converts an Apple Color Emoji font (or another CBDT bitmap emoji font, such as Samsung's or Noto's) into a font Windows accepts as "Segoe UI Emoji", and installs it.

> **Experimental.** Installing changes one registry value for the whole PC. `emoji-win restore` puts it back.

<img width="420" height="729" alt="apple emoji win on demo" src="https://github.com/user-attachments/assets/6c78d21d-e22b-459e-8f67-4f0fdaf7125d" />

## Quick start

You need [Rust](https://rustup.rs) to build it.

1. Download `AppleColorEmoji-Linux.ttf` from [apple-emoji-ttf releases](https://github.com/samuelngs/apple-emoji-ttf/releases) into `fonts/`. Take the newest release: older ones lack recent emoji.
2. Recommended: also download `AppleColorEmoji.ttf` from the older [v18.4 release](https://github.com/samuelngs/apple-emoji-ttf/releases/tag/v18.4) into `fonts/`. Its pictures are larger (160 px, not 96 px), and it has ♀️, ♂️ and ⚕️, which newer releases lack.
3. Convert, with the older font last (leave it out if you skipped step 2):

   ```powershell
   .\emoji-win.bat convert fonts\AppleColorEmoji-Linux.ttf fonts\AppleColorEmojiForWindows.ttf fonts\AppleColorEmoji.ttf
   ```

4. Install it (asks for administrator rights), then restart Windows:

   ```powershell
   .\emoji-win.bat install fonts\AppleColorEmojiForWindows.ttf
   ```

To go back to the Windows emoji, run this and restart:

```powershell
.\emoji-win.bat restore
```

On macOS and Linux, `./emoji-win.sh convert` works the same way.

## Commands

| Command | What it does |
| --- | --- |
| `emoji-win` | Interactive menu |
| `emoji-win convert <input.ttf> <output.ttf> [older.ttf]` | Convert a font, taking larger and missing pictures from an older one if given |
| `emoji-win install <font.ttf>` | Use a converted font as the Windows emoji font |
| `emoji-win restore` | Go back to the original Windows emoji |
| `emoji-win diagnose <font.ttf>` | List what would stop a font from working on Windows |
| `emoji-win analyze <font.ttf>` | Show tables, character maps and bitmap sizes |

To build a standalone `emoji-win.exe`, run `cargo build --release` in `converter/`. It ends up in `converter/target/release/` and needs nothing else installed.

## What conversion does

- **Adds outlines.** Windows GDI refuses fonts without a `glyf` table, which is why Office and other desktop apps ignored the font. The outlines are traced from the artwork, so apps that cannot draw colour show a black-and-white emoji instead of a blank.
- **Adds small bitmap sizes** (12 to 64 px), resampled in full colour. Windows shrinks bitmaps poorly, so a single large size looks jagged in text.
- **Translates emoji sequences.** Apple's font joins flags, skin tones and families with rules Windows ignores (`morx`). They are rewritten as `GSUB` rules, so a flag shows as a flag and not as separate letters.
- **Turns right-facing emoji around.** Current apple-emoji-ttf releases draw 🚶‍➡️ and similar emoji facing left.
- **Borrows from an older font**, if you give one: pictures the newer font lacks or has smaller. Emoji that Apple redrew in between keep their new look.
- **Keeps the largest artwork** untouched as the largest size.
- **Matches Segoe UI Emoji's line height, size and position**, so emoji are not clipped and don't overlap other lines.

The result is larger than the source font: about 145 MB for the current Apple font.

## How installing works

The converted font is copied to `C:\Windows\Fonts` under its own name, and the `Segoe UI Emoji (TrueType)` registry value is pointed at it. `seguiemj.ttf` is never modified, so Windows file protection does not get in the way.

If you used version 1.x, which overwrote `seguiemj.ttf`, `emoji-win restore` asks Windows to repair that file and falls back to the backup in `C:\FontBackup`.

## Troubleshooting

- **Old emoji still show:** restart Windows, not just the app.
- **Some emoji are boxes:** the source font is older than those emoji. `diagnose` tells you which Unicode version it lacks. Convert a newer release.
- **♀️, ♂️ or ⚕️ is blank on its own:** current apple-emoji-ttf releases have no picture for these three. Convert with the older font as well, see step 2.
- **Very large emoji look soft:** convert with the older font as well. Emoji newer than that font stay at 96 px.
- **An app still shows other emoji:** some apps ship their own emoji and ignore the Windows font.
- **A Windows update brought the old emoji back:** run `install` again.

## Fonts and licensing

This tool is MIT licensed, see [LICENSE](LICENSE). It contains no fonts. Apple Color Emoji belongs to Apple and Segoe UI Emoji to Microsoft: only convert fonts you have the right to use, and don't redistribute them.

Thanks to [apple-emoji-ttf](https://github.com/samuelngs/apple-emoji-ttf) by [@samuelngs](https://github.com/samuelngs) for the source fonts.
