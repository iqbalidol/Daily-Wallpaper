# Daily Wallpaper

**Wonderful Indonesia Wallpaper** — aplikasi wallpaper Windows bergaya Bing Wallpaper:
mengganti wallpaper desktop secara otomatis dari galeri foto Indonesia, lengkap dengan
tray, jadwal ganti, dan dukungan multi-monitor.

> Nama repository: **Daily Wallpaper**. Nama aplikasi yang tampil: **Wonderful Indonesia Wallpaper**.

## Fitur

- **Galeri dari feed JSON**: tambahkan sumber gambar lewat URL JSON, atau pakai galeri bawaan.
- **Ganti wallpaper otomatis** dengan interval (1 menit – sekali sehari), atau tombol
  **Set as wallpaper** kapan saja.
- **Multi-monitor**: pilih `All displays` atau monitor tertentu; setiap layar bisa punya
  wallpaper sendiri (memakai `IDesktopWallpaper` Windows).
- **Mode Fit**: Fill screen, Fit to screen, Stretch, Center, Tile.
- **Favorit, hapus, slideshow pratinjau**, dan **Undo / History**.
- **Tray**: tutup jendela tetap berjalan di tray; menu Show / Change wallpaper now / Quit.
- **Start with Windows** (mulai tersembunyi di tray saat sign-in).
- **Satu instance**: membuka aplikasi lagi hanya memunculkan jendela yang sudah berjalan.
- **Tema terang/gelap**, judul jendela tanpa border dengan sudut membulat.

## Unduh & Pasang

Installer satu file tersedia di halaman **Releases**:

1. Unduh `WonderfulIndonesiaWallpaper-Setup.exe`.
2. Jalankan. Aplikasi dipasang ke `%LOCALAPPDATA%\Programs\Wonderful Indonesia Wallpaper`
   dan shortcut Start Menu dibuat otomatis.

## Build dari Sumber

Persyaratan (Windows):

- Rust toolchain (stable) dengan target MSVC
- Windows SDK (untuk `rc.exe` yang meng-embed ikon `.exe`) dan MSVC Build Tools

```powershell
git clone https://github.com/iqbalidol/Daily-Wallpaper.git
cd Daily-Wallpaper\app

# aplikasi
cargo build --release --bin daily_desktop

# installer (setelah build release di atas)
cargo build --release --bin installer
Copy-Item target\release\installer.exe dist\WonderfulIndonesiaWallpaper-Setup.exe
```

Menjalankan langsung:

```powershell
cargo run --release --bin daily_desktop
```

Opsi baris perintah:

| Argumen                   | Fungsi                                                                                                       |
| ------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `--tray`                  | Mulai tersembunyi di tray (dipakai saat sign-in)                                                             |
| `--screenshot <file.png>` | Mode uji: render beberapa frame lalu simpan screenshot dan keluar (`DD_SHOT_SIZE=540x980` untuk ukuran lain) |

## Struktur Proyek

```
app\                     crate Rust
  src\main.rs            aplikasi lengkap (UI, feed, cache, wallpaper, tray)
  src\bin\installer.rs   pembuat installer satu file
  src\bin\imgstat.rs     utilitas statistik gambar untuk uji screenshot
  build.rs               ikon exe + daftar feed yang dibawa installer
  assets\                logo (png/ico)
Gallery\                 gambar contoh, feed JSON, bahan mentah
  Images\                gambar untuk GitHub Pages
  *.json                 feed yang otomatis dibawa installer
```

## Galeri dan Feed

- Feed adalah **array JSON** berisi URL gambar atau objek
  `{ "url": "...", "title": "...", "copyright": "..." }`.
- File `Gallery\*.json` otomatis ikut dibundel installer ke folder `feeds\` di instalasi,
  lalu muncul sebagai galeri di aplikasi. Gambar baru diunduh saat galeri dipilih.

## Penyimpanan Data

| Lokasi                                                   | Isi                                                                 |
| -------------------------------------------------------- | ------------------------------------------------------------------- |
| `%LOCALAPPDATA%\DailyDesktop\settings.json`              | pengaturan (galeri aktif, interval, fit, tema, favorit, monitor, …) |
| `%LOCALAPPDATA%\DailyDesktop\cache\`                     | indeks dan gambar yang sudah diunduh                                |
| `%LOCALAPPDATA%\Programs\Wonderful Indonesia Wallpaper\` | hasil instalasi                                                     |

## Lisensi

Belum ditentukan.
