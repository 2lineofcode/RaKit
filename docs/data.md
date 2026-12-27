# Data dan isolasi dev

Profil normal RaKit Native menggunakan direktori RaKit yang sama sesuai [D11](decisions.md#d11-profil-normal-memakai-direktori-data-rakit). Fase 0 hanya memilih lokasi, tanpa membuka SQLite, pengaturan, atau kredensial pengguna.

## Lokasi

| Data | RaKit lama | RaKit Native |
| --- | --- | --- |
| Root profil normal | `~/Documents/RaKit` | `~/Documents/RaKit` |
| SQLite | `rakit.sqlite3` di root | Sama, lewat SQLite bawaan macOS |
| Settings, shortcut | `settings.json`, `keybindings.json` | Sama |
| Notes | `notes/` di root | Sama |
| Bundle ID | `dev.rakit.desktop` | `dev.rakit.native.dev` |
| Kata sandi SSH | Keychain `dev.rakit.desktop.ssh-password` | File di `~/Documents/RaKit/ssh-passwords/` (izin `0600`, [D34](decisions.md#d34-kata-sandi-ssh-disimpan-di-file-lokal)) |
| Kata sandi PostgreSQL | Keychain `dev.rakit.desktop.database-password` | File `~/Documents/RaKit/database-passwords.json` (izin `0600`) bila diingat ([D32](decisions.md#d32-kata-sandi-postgresql-bisa-diingat-di-file-lokal)) |
| API key AI | Keychain `dev.rakit.desktop.ai-api-key` | File `~/Documents/RaKit/ai-keys.json` (izin `0600`, [D23](decisions.md#d23-api-key-ai-disimpan-di-file)) |

## Aturan

1. Semua path profil berasal dari `DataDir`. Profil normal sama untuk build debug dan release.
2. `make run` memakai profil normal ([D24](decisions.md#d24-profil-normal-dibuka-untuk-ditulis)); `make run-isolated` memakai `target/dev-profile`. Field khusus native disimpan di `native-settings.json`, karena RaKit mereset `settings.json` yang memuat field asing. Salinan sebelum tulisan pertama ada di `backups/before-native/`. Tes dan benchmark menggunakan `RAKIT_DATA_DIR` yang absolut dan terisolasi. Penjaga menguji symlink dan menolak pengalih yang menuju profil normal.
3. Buktikan kompatibilitas melalui fixture dari skema dan format RaKit sebelum fitur boleh menulis ke profil normal. Siapkan cadangan sebelum penulisan pertama yang mengubah format.
4. Skema awal mengikuti baseline 001 RaKit. Migrasi append-only harus punya jalur kembali yang teruji.
5. Kata sandi SSH yang disimpan berada di file lokal (D34). Kata sandi PostgreSQL diminta saat membuka koneksi, kecuali sudah diingat (D32). API key AI disimpan di file dan dibedakan menurut profil dan URL dasar server (D23). Sejak D35, ketiganya berada di root profil. Saat profil normal dibuka, RaKit memindahkan kredensial file dari Application Support. Kredensial ini berupa teks biasa dan bisa ikut sinkronisasi Documents atau backup.

## Benturan saat dua aplikasi berjalan bersamaan

| Sumber daya | Risiko | Penanganan di dev |
| --- | --- | --- |
| Hotkey Quake `Cmd+Shift+X` | Pendaftaran kedua gagal, atau aplikasi yang salah merespons | Quake nonaktif secara default |
| Ping dan tunnel yang dilanjutkan otomatis | Probe dobel, port lokal bentrok | Autostart nonaktif, database dev kosong |
| Konfigurasi Codex milik pengguna | Relay notifikasi saling menimpa | Setup Codex ditolak di profil dev; format relay sama dengan RaKit lama sehingga setup yang sudah ada tetap bekerja |
| `TERM_PROGRAM=RaKit` di shell | Skrip pengguna menganggap keduanya sama | Dipertahankan demi paritas, ditinjau saat cutover |
| Ikon menu bar | Dua ikon yang mirip | Ikon dev diberi tanda |

## Cutover

Penggantian aplikasi di akhir roadmap memerlukan paritas fitur, cadangan otomatis sebelum penulisan yang mengubah format, serta alur kembali ke RaKit lama yang sudah diuji.

## Status porting saat ini

| File | Akses RaKit Native |
| --- | --- |
| `keybindings.json` | Hanya dibaca, di profil mana pun |
| `settings.json` | Profil RaKit hanya dibaca; panel Settings menulis hanya bila `RAKIT_DATA_DIR` diisi, key lain dipertahankan |
| `terminal-background-<uuid>.jpg` | Dibuat hanya bila `RAKIT_DATA_DIR` diisi |
| `native-window-frame.json` | Ukuran, posisi, dan layar jendela normal ditulis di profil aktif. File ini khusus RaKit Native. |
| `rakit.sqlite3` (`saved_commands`, `palette_recents`) | Profil RaKit hanya dibaca; ditulis hanya bila `RAKIT_DATA_DIR` diisi |
| `rakit.sqlite3` (`terminal_workspace`) | Profil RaKit hanya dibaca; layout ditulis hanya bila `RAKIT_DATA_DIR` diisi |
| `rakit.sqlite3` (`terminal_history`) | Profil RaKit hanya dibaca; history lokal ditulis hanya bila `RAKIT_DATA_DIR` diisi |
| `rakit.sqlite3` (`database_profiles`) | Format baris sama dengan RaKit; ditulis untuk profil SQLite bila profil bisa ditulis (D24) |
| `rakit.sqlite3` (`database_snippets`, `database_query_links`, `database_query_targets`) | Format RaKit lama. Native menulis snippet SQLite, tautan folder, dan tujuan eksekusi file kueri bila profil bisa ditulis. |
| `queries/<ID koneksi>/` dan folder kueri tertaut | SQL UTF-8 hingga 64 KiB. Draf ditulis setelah 600 ms tanpa perubahan. Tulis ulang memeriksa revisi file. Melepas tautan atau menghapus profil mempertahankan file. |
| `rakit.sqlite3` (`ssh_tunnels`) | Profil RaKit hanya dibaca; Port Forwarding menulis hanya bila `RAKIT_DATA_DIR` diisi |

Penulisan layout ke profil RaKit diaktifkan setelah kompatibilitas dua arah diuji pada tahap validasi. Layout dengan host SSH tetap memakai format v1. Pane dipulihkan dalam keadaan terputus dan host dibaca ulang saat Reconnect. Layout yang gagal dipulihkan tidak ditimpa.

## Pemulihan tampilan Native

`native-workspace-state.json` berada di root profil dan menyimpan halaman terakhir, direktori kerja terminal lokal, serta posisi tampilan Notes, Database, SSH, Network Tools, Git, Settings, dan pratinjau file lokal. Layout tab dan split terminal tetap memakai format SQLite lama. State ditulis secara atomik oleh worker layout, tanpa mengubah format lama.

Pemulihan membuka kembali rujukan ke file kueri yang sudah disimpan. Tab kueri baru dapat dibuka kembali dalam keadaan kosong. Riwayat undo, isi terminal, isian sensitif, draf editor yang belum disimpan, proses, koneksi, transfer, dan kueri yang sedang berjalan tidak dimulai ulang.
