# Asal kode

Sebagian kode RaKit diadaptasi dari versi Tauri pada commit `3cab6227`. File terkait menandai asalnya di komentar. Dokumen ini catatan asal-usul saja; repo lama tidak lagi diikuti ([D36](decisions.md#d36-rakit-berdiri-sendiri)).

Kode yang diadaptasi dari Warp mengikuti aturan lisensi di [D15](decisions.md#d15-kode-warp-boleh-diadaptasi).

## Pemindahan pertama

`rakit-terminal` membawa enumerasi sesi POSIX, retry cleanup, dan tes retry dari `src-tauri/src/terminal/session.rs` pada `3cab6227`. Worker mempertahankan kepemilikan PID sampai proses turunan dibersihkan. Sesi lokal memakai `portable-pty` dan `alacritty_terminal` dengan batas ukuran dari RaKit.


## Integrasi lokal dan scrollback

Pembungkus startup zsh dan frame OSC 777 `ready`/`busy` diadaptasi dari `src-tauri/src/terminal/integration/` pada `3cab6227`. Jalur lokal mempertahankan custom `ZDOTDIR` dan validasi path. Direktori pembungkus dihapus setelah worker selesai. Shell Fase 0 menyimpan history dalam memori sesi.

Patch Alacritty memakai sumber `alacritty_terminal` 0.26.0 dari crates.io, dengan lisensi Apache-2.0 dan tes unit sumbernya. Tes workspace juga memeriksa reflow, pencarian, seleksi, warna, dan karakter gabungan pada baris dingin.


## System Monitor

Kolektor dari `src-tauri/src/desktop/tray/` dan format layout dari `src-tauri/src/core/storage/system_monitor.rs` diadaptasi dari RaKit `3cab6227`. Dashboard memakai worker GPUI dan mengakses SQLite lewat `DataDir`. Port TCP detail PID memakai parser Local Ports dengan kueri yang dibatasi ke PID terpilih. Tes sensor, delta, identitas proses, dan format layout lama ikut dipindahkan.


## Menu bar

Status item AppKit di `rakit-platform` membawa format angka, warna titik, dan padding tetap dari `src-tauri/src/desktop/tray/mod.rs` RaKit. Popup GPUI mengikuti susunan `src/app/tray/MonitorPopup.tsx` dan `monitor.css`. Daftar Ping memakai probe yang sama dengan Network Tools. Ringkasan proses dan delta counter jaringan memakai kolektor System Monitor. Tes Notes membawa kasus RaKit yang menghitung catatan dari metadata walaupun isi Markdown tidak valid.

## Database (SQLite)

`rakit-core/src/database` diadaptasi dari RaKit `3cab6227`: format profil dari `core/storage/database.rs`, lalu katalog, preview, Properties, dan aturan authorizer SQL dari `database/{mod,preview,properties,query_engine,query_write}.rs`. UI GPUI ditulis ulang mengikuti `DatabaseExplorer.tsx`, `DatabasePane.tsx`, dan `database-workspace.css`. Ikon Codicons dan logo SQLite disalin dari RaKit. Kasus tes lama untuk edit baris belum semuanya dipindahkan.

File kueri, snippet, perubahan skema, diagram ER, dan SQL AI mengikuti handler Database dan komponen di `src/features/database/`. File kueri dan snippet mempertahankan format profil lama. SQL AI memakai transport AI yang juga dipakai Terminal dan Notes.
