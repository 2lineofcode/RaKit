# Peta pakai ulang kode RaKit

Sumber: `/Users/adit/Workspaces/@personal/RaKit`, cabang `master` pada `3cab6227` plus perubahan yang belum di-commit per 24 Desember 2026. RaKit lama hanya dibaca, tidak diubah.

## Ukuran

Backend lama 99.702 baris Rust; frontend 30.927 baris TypeScript/TSX. Dari Rust, 44.070 baris berada di file tanpa rujukan Tauri, 29.518 baris di file yang menyentuh Tauri, dan 26.114 baris adalah tes.

| Modul | Tanpa Tauri | Menyentuh Tauri | Tes | Perlakuan |
| --- | ---: | ---: | ---: | --- |
| core | 2.694 | 207 | 2.345 | Salin; `storage/commands.rs` jadi method biasa |
| terminal: root, integration, remote | 5.070 | 1.871 | 1.276 | Salin; pisahkan `owner`, IPC dan antrean WebView |
| terminal: history, completion | 2.296 | 331 | 1.557 | Salin hampir utuh |
| terminal: git | 2.806 | 825 | 4.929 | Salin; tulis ulang `commands.rs` |
| terminal: explorer, actions, codex_setup | 0 | 3.083 | 451 | Logika tercampur handler, perlu dibelah |
| terminal: native_metal | 1.973 | 2.398 | 0 | Ambil model grid; surface WebView dibuang |
| terminal/tests | – | – | 8.889 | Bawa sebagai jaring pengaman regresi |
| ssh | 2.995 | 922 | 1.361 | Salin; handler ditulis ulang |
| network_tools | 2.148 | 1.887 | 1.584 | Salin; `Webview`/`AppHandle` diganti event |
| notes | 995 | 779 | 418 | Salin; dialog file diganti |
| settings | 1.345 | 1.324 | 0 | Salin model, file dan tema |
| database | 19.969 | 11.415 | 2.932 | Salin per konektor di fase akhir |
| desktop | 1.773 | 4.218 | 372 | Ambil kolektor metrik dan aturan Quake; UI ditulis ulang |

"Menyentuh Tauri" dihitung per file, bukan per baris. Banyak file hanya memakai Tauri di handler IPC di bagian bawah, jadi logika di atasnya tetap bisa dipakai. "Tanpa Tauri" juga belum berarti bebas AppKit atau WebKit.

Frontend tidak bisa dipakai ulang sebagai kode. Yang berharga adalah aturan perilakunya, terutama di `src/features/terminal` (11.902 baris), dan kasus ujinya di `tests/`.

## Pola pemindahan

| Di RaKit lama | Di rakit-rs |
| --- | --- |
| `#[tauri::command]` + `State<T>` | Method pada service yang dipanggil langsung UI |
| `owner(&Webview)` | Dihapus; tidak ada lagi pemanggil JavaScript yang perlu disaring |
| Validasi input, cwd, ukuran di handler | **Dipertahankan**, pindah ke method service |
| `app.emit(...)`, polling `terminal_read` | Channel event berbatas + waker UI |
| `tauri::async_runtime` | Runtime Tokio milik aplikasi |
| `tauri::Url` | Crate `url` |
| `document_dir()` | `DataDir`, lihat [data](data.md) |
| Dialog, notifikasi, hotkey dari plugin Tauri | Adapter di `rakit-platform` |
| `serde` hanya untuk IPC | Dihapus; `serde` untuk file dan database tetap |

## Urutan membelah Terminal

`session.rs` membuat `native_metal::Model` di dalam `spawn_configured`, dan worker PTY menulis langsung ke sana. Model itu sekaligus memegang grid alacritty dan penjadwalan gambar AppKit. Titik potongnya di sini:

1. **Grid** (dibawa): `Term`, parser, balasan DSR/DA/OSC, OSC 777, resize, scrollback, seleksi, pencarian, snapshot blok, penahan gambar ulang 24 ms.
2. **Penjadwalan gambar** (dibuang): `SURFACES`, `CAMetalLayer`, retry drawable, oklusi, hit-test WebView.
3. **Penghubung**: grid menaikkan nomor revisi dan membangunkan UI paling banyak sekali per frame.

Renderer Metal lama tidak dibawa. Ia tetap menjadi acuan untuk metrik sel, glyph lebar, ligatur, dan kursor.

## Aturan menyalin

- Catat commit asal di pesan commit saat menyalin sebuah modul.
- Pindahkan tesnya pada commit yang sama dan jalankan sebelum merapikan kode.
- Jangan salin modul sebelum ada pemakainya.
- Perbaikan bug di RaKit lama selama migrasi diperiksa ulang di awal tiap fase dengan `git log 3cab6227..`.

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
