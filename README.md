# Daily Wallpaper

**Wonderful Indonesia Wallpaper** — a Bing Wallpaper-style Windows app: it rotates
your desktop wallpaper automatically from Indonesian photo galleries, complete with
a tray icon, a change schedule, and multi-monitor support.

> Repository name: **Daily Wallpaper**. App display name: **Wonderful Indonesia Wallpaper**.

## Features

- **Galleries from JSON feeds**: add image sources via a JSON URL, or use the bundled galleries.
- **All Images**: the last entry in the gallery dropdown combines every gallery in one list.
  If some pictures are not saved yet, a confirmation shows how many and the approximate
  download size before downloading them; a progress bar follows loading.
- **Shared cache**: pictures already downloaded by any gallery are reused by the others,
  and only a small thumbnail plus the file bytes are kept in memory for each picture.
- **Automatic wallpaper changes** at an interval (1 minute – once a day), or the
  **Set as wallpaper** button at any time.
- **Multi-monitor**: pick `All displays` or a specific monitor; each screen can have
  its own wallpaper (using Windows `IDesktopWallpaper`).
- **Fit modes**: Fill screen, Fit to screen, Stretch, Center, Tile.
- **Favourites, delete, preview slideshow**, and **Undo / History**.
- **Tray**: closing the window keeps it running in the tray; Show / Change wallpaper now / Quit menu.
- **Start with Windows** (starts hidden in the tray at sign-in).
- **Single instance**: opening the app again just brings up the running window.
- **Light/dark theme**, borderless window title with rounded corners.

## Download & Install

A one-file installer is available on the **Releases** page:

1. Download `WonderfulIndonesiaWallpaper-Setup-v0.1.6.exe`.
2. Run it. The app installs to `%LOCALAPPDATA%\Programs\Wonderful Indonesia Wallpaper`
   and a Start Menu shortcut is created automatically.

## Build from Source

Requirements (Windows):

- Rust toolchain (stable) with the MSVC target
- Windows SDK (for `rc.exe`, which embeds the `.exe` icon) and MSVC Build Tools

```powershell
git clone https://github.com/iqbalidol/Daily-Wallpaper.git
cd Daily-Wallpaper\app

# app
cargo build --release --bin daily_desktop

# installer (after the release build above)
cargo build --release --bin installer
Copy-Item target\release\installer.exe dist\WonderfulIndonesiaWallpaper-Setup-v0.1.6.exe
```

`app\make-installer.bat` runs both release builds and names the installer from the
version in `Cargo.toml`.

Run directly:

```powershell
cargo run --release --bin daily_desktop
```

Command-line options:

| Argument                   | Purpose                                                                                                      |
| -------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `--tray`                   | Start hidden in the tray (used at sign-in)                                                                    |
| `--screenshot <file.png>`  | Test mode: render a few frames, save a screenshot and exit (`DD_SHOT_SIZE=540x980` for a different size)      |

## Project Structure

```
app\                     Rust crate
  src\main.rs            the whole app (UI, feeds, cache, wallpaper, tray)
  src\bin\installer.rs   one-file installer builder
  src\bin\imgstat.rs     image statistics utility for screenshot tests
  build.rs               exe icon + list of feeds the installer ships
  assets\                logo (png/ico)
Gallery\                 sample images, JSON feeds, raw material
  Images\                images for GitHub Pages
  *.json                 feeds the installer bundles automatically
```

## Galleries and Feeds

- A feed is a **JSON array** of image URLs or objects
  `{ "url": "...", "title": "...", "copyright": "..." }`.
- `Gallery\*.json` files are bundled by the installer into the installation's
  `feeds\` folder and then appear as galleries in the app. Images are downloaded
  only when a gallery is selected.

## Data Storage

| Location                                                   | Contents                                                             |
| ---------------------------------------------------------- | -------------------------------------------------------------------- |
| `%LOCALAPPDATA%\DailyDesktop\settings.json`                | settings (active gallery, interval, fit, theme, favourites, monitors, …) |
| `%LOCALAPPDATA%\DailyDesktop\cache\`                       | index and already-downloaded images                                  |
| `%LOCALAPPDATA%\Programs\Wonderful Indonesia Wallpaper\`   | installation                                                         |

## License

Not decided yet.
