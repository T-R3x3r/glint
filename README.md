<p align="center"><img src="assets/icon/app.png" width="96" alt=""></p>
<h1 align="center">Glint</h1>
<p align="center">Screenshots and screen recording for Windows. Native, fast and yours.</p>
<p align="center"><a href="https://glint.simonwagenfuehrer.com">Website</a> · <a href="https://glint.simonwagenfuehrer.com/features">All features</a> · <a href="https://github.com/T-R3x3r/glint/releases/latest/download/glint.exe">Download</a></p>

<p align="center"><img src="docs/demo.webp" width="860" alt="A recording with automatic zooms, a smooth cursor, keystrokes and a camera"></p>

One key opens the capture bar. One click starts a recording. The result is in the clipboard at
once, and a small card at the edge of the screen lets you copy, save, drag, pin or edit it.

- **Local, or in your own cloud.** Glint has no server and no account. All files stay on your
  computer. If you connect OneDrive, Dropbox, Google Drive, MEGA or Nextcloud, one click uploads a
  capture and copies the link.
- **No other network access.** Glint sends nothing until you connect a cloud, and then only to that
  cloud. For OneDrive and Dropbox, it asks you before it downloads the tool rclone. Glint also does
  not look for new versions: *Settings > About* opens the list of releases.
- **Light in the background.** The tray process has 1.7 MB of private memory and uses no CPU time.
- **Instant.** The overlay is on the screen 15 to 40 ms after you press the key, or 70 ms after a
  long break.
- **One file.** `glint.exe` has about 8 MB and needs no runtime.
- **At home in Windows 11.** Mica, the Fluent icons, your accent color, and light or dark mode.
- **English, German, French and Spanish.** Glint uses the display language of Windows, or the
  language that you select in *Settings > General*.

## What it does

### Capture

![The All-In-One bar](docs/all-in-one.webp)

- All-In-One bar with area, fullscreen, window, scrolling, self-timer, text and recording. It
  keeps your last area.
- Area selection with magnifier, crosshair, size fields, aspect ratios, and the usual keys:
  Shift for a square, Alt from the center, Space to move or to pick a window.
- Window captures with rounded corners and a shadow, on your wallpaper or on a transparent
  background, also when other windows cover them. You can change the background later in the
  editor.
- Scrolling capture in both directions, with a live preview and auto-scroll. Fixed headers
  appear only one time.
- Text recognition on your computer. Tables keep their columns, so you can paste them into a
  spreadsheet. Code and terminal text keep each sign and the indentation, if the font is
  installed, also when they are parts of a page with other text. The text of a long page is
  complete. QR codes also work.
- Correct colors on screens in HDR mode. Image files store the resolution of the screen, thus
  other apps show them in their original size.

### Quick Access

![The cards after a capture](docs/quick-access.webp)

Each capture appears as a card with its size. Drag it into any app, copy it, save it, pin it above all
windows, share it, or open the editor. The Space key shows a large preview, which also plays
videos and GIFs. The menu of the card turns, flips and scales the
picture, prints it and copies its text. A long picture can use more than one page. The history
keeps your last captures and the files that you opened, and restores them. Deleted captures go to
the recycle bin.

### Share with your own cloud

![A card with the link of the cloud](docs/cloud.webp)

Connect a cloud in *Settings > Cloud*. Then the cloud button of a card, or Ctrl+U, uploads the
capture, and the link is in the clipboard. The card shows the progress, and then the link. If you
change the capture later, Glint replaces the file and the link stays the same. The history and
both editors have the same button.

| | Cloud | Sign-in | Link |
| --- | --- | --- | --- |
| <img src="assets/cloud/onedrive.png" width="20" align="center" alt=""> | OneDrive | In the browser, through rclone or with an own app key | Everyone with the link. A company can limit it to its own people |
| <img src="assets/cloud/dropbox.png" width="20" align="center" alt=""> | Dropbox | In the browser, through rclone or with an own app key | Everyone with the link |
| <img src="assets/cloud/google.png" width="20" align="center" alt=""> | Google Drive | In the browser, with an own app key | Everyone with the link |
| <img src="assets/cloud/mega.png" width="20" align="center" alt=""> | MEGA | In the free app MEGAcmd | Everyone with the link |
| <img src="assets/cloud/nextcloud.png" width="20" align="center" alt=""> | Nextcloud | In the browser, with the address of your server | Everyone with the link, if the server permits it |

*Settings > General > After Capture* can upload each screenshot or each recording automatically.
You can also upload without a link, or delete a file from the cloud in the menu of its card.

OneDrive, Dropbox and Google Drive let only registered apps sign in. For OneDrive and Dropbox you
need no registration: Glint signs in through the free open source tool [rclone](https://rclone.org),
which it downloads one time after you agree (32 MB). Google Drive needs an own app key.
[docs/cloud-setup.md](docs/cloud-setup.md) has the steps, and tells what Glint can do in your
account.

### Annotate

![The annotation editor](docs/annotate.webp)

Arrows, boxes, ellipses, lines, text, counters, pencil, highlighter that snaps to text,
spotlight, blur and pixelate that cannot be reversed, crop, combined images, and backgrounds
with padding, shadow, corners, and a ratio or an exact size such as 1200 × 630. Projects stay
editable. The pipette takes a color from any place on the screen. Each tool has a one-letter
shortcut that you can change.

### Record

![The recording controls](docs/recording.webp)

MP4 with up to 120 frames per second, or GIF. H.264 has limits: an area larger than 2560 × 1600
uses up to 60 frames, and an area larger than 3840 × 2160 is made a little smaller. System sound, microphone, camera, highlighted
clicks, keystrokes, countdown, pause, restart, and Do Not Disturb during the recording. The
encoder of your graphics card does the work. The microphone and the system sound can go to
separate audio tracks.

Glint writes each recording to the disk while it runs. After a crash, a sign-out or a power
failure, the recording is back in the history at the next start. If an error stops the
recording, Glint keeps the part up to that moment.

### Edit the recording

![The video editor](docs/video-editor.webp)

*Record in Studio Mode* keeps the screen, the cursor, the camera and both sounds apart. After
the recording, the editor opens with a zoom at each click, which stays while you type. If the
keystroke display is off, the recording contains only the times of typed keys, not the text. You can
cut, change the zooms, change the size and the style of the cursor, smooth its motion, move
the camera, set a background and add motion blur. A ratio such as 9:16 cuts the video, and the
visible part follows the cursor. In a video from another app, *Alignment* selects the visible
part. Click the camera during the recording to show
it on the full screen. Export as MP4 or GIF, or copy the file directly.
The expected file size is visible before the export.

## Install

Download `glint.exe` from the [releases](../../releases) and start it. The welcome window can
install it for your user account. No administrator rights are necessary. You can remove it in
the Windows settings, like any other app.

To update, download the new `glint.exe` and start it. Glint asks before it replaces the old
version. Your settings and your capture history stay.

The file has no signature. At the first start, Windows can show *Windows protected your PC*.
Select *More info* and then *Run anyway*, or build the program from the source.

Requirements: Windows 11, or Windows 10 version 2004 or later.

## Shortcuts

| Key | Action |
| --- | --- |
| PrintScreen | All-In-One |
| Ctrl+Shift+4 | Capture area |
| Ctrl+Shift+3 | Capture fullscreen |
| Ctrl+Shift+5 | Record screen |
| Ctrl+Shift+6 | Record now: one press, last area, no questions |
| Ctrl+Shift+2 | Capture text |

The settings list all actions. Each of them can have its own shortcut.

These keys operate during a capture:

| Key | Action |
| --- | --- |
| A, F, W, S, T, O, R | The buttons of the All-In-One bar, from left to right |
| Enter, Ctrl+C | Capture the area, or only copy it |
| Arrow keys, area selection | Move the cursor by 1 pixel, with Ctrl by 10 pixels |
| Arrow keys, All-In-One | Move the area by 1 pixel, with Shift by 10 pixels. Ctrl changes the size |
| Shift | Window: transparent background. Other captures: no background preset |
| Ctrl | Also copy to the clipboard. While you move an edge: do not snap to windows |
| Space | Select a window, or move the area while you draw it |
| Ctrl+C, S, E, P, U, W, Space, Delete | On a card: copy, save, edit, pin, upload, close, preview, delete. Move the mouse on the card first |
| Ctrl+U in the history and the editors | Upload to your cloud and copy the link |
| Ctrl+C in the annotation editor | Copy the picture and close the window. With a selected object the window stays open, and Ctrl+V adds the object again |
| Alt + Save on a card | Asks for the folder, or does not ask: the opposite of your setting |

In the settings and the editors, Tab and Shift+Tab go to the next control, the arrow keys change
it, and Space or Enter operates it. All controls have names for screen readers. Ctrl+W closes the
window.

## Commands

Other programs can start all functions with links or with the command line:

```
glint.exe capture-area?action=copy
glint.exe "record?mode=gif&x=100&y=100&width=1280&height=720"
start glint://ocr
```

Names: `all-in-one`, `capture-area`, `capture-window`, `capture-fullscreen`,
`capture-previous`, `scrolling`, `self-timer`, `ocr`, `record`, `record-now`, `record-stop`,
`record-pause`, `annotate-last`, `open?path=`, `open-clipboard`, `pin?path=`, `history`,
`overlays-toggle`, `pins-toggle`, `upload?path=`, `upload-last`, `settings`.

`glint.exe --help` shows this list, and an unknown name gives an error with the nearest name.
The exit code is 0, or 2 for a wrong command, parameter or file.
`action` can be `copy`, `save`, `annotate`, `pin`, `upload` or `overlay`. Links work only when
*Allow the glint:// URL scheme* is on in the advanced settings.

## Build

```
cargo build --release
bash tools/release.sh         # Git Bash, a file for a release without local paths
```

You need Rust with the MSVC toolchain and the Windows SDK.

The program is one executable with two roles. The **agent** owns the tray icon and the
shortcuts and loads no graphics libraries. The **worker** shows all windows. When it has
nothing to do, it gives its memory back and waits for the next command (55 to 100 MB reserved,
less than 3 MB in use). *Keep Glint ready* in the settings turns this off: the worker then ends after one
minute, and the first capture takes about 0.3 s.

| Folder | Content |
| --- | --- |
| `src/ui`, `src/gfx` | A small immediate-mode toolkit on Direct2D and DirectComposition |
| `src/select.rs`, `src/scroll`, `src/ocr.rs` | Selection overlay, scrolling capture, text recognition |
| `src/annotate` | Annotation editor |
| `src/record` | Screen, sound, camera, MP4 and GIF |
| `src/studio` | Video editor and export |
| `src/cloud`, `src/net.rs` | Sign-in, uploads and links for each cloud, on the HTTP client of Windows |
| `src/lang` | The texts in German, French and Spanish. A new language needs one more file |
| `tests/ui` | A synthetic desktop and scripts that drive the real interface without a visible window |

```
cargo test
bash tests/ui/smoke.sh      # Git Bash, needs a release build
bash tests/ui/cloud.sh      # uploads to a server on this computer that imitates the clouds
bash tests/ui/pictures.sh   # makes the pictures of this page
python tests/ui/real/real.py  # uses the real mouse, keyboard, clipboard and sound for 5 minutes
```

## License

[MIT](LICENSE). [THIRD-PARTY.txt](THIRD-PARTY.txt) lists the components of other authors and the
sources of the cloud logos, which are trademarks of their owners.

Glint is an independent project. It has no connection to CleanShot X or its maker.
