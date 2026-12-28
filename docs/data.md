# Data dan profil

## Lokasi

Profil normal ada di `~/Documents/RaKit`, dipakai build debug maupun release ([D11](decisions.md#d11-profil-normal-memakai-direktori-data-rakit), [D24](decisions.md#d24-profil-normal-dibuka-untuk-ditulis)).

| Data | Tempat |
| --- | --- |
| SQLite | `rakit.sqlite3`, lewat SQLite bawaan macOS |
| Settings dan shortcut | `settings.json`, `keybindings.json`, `native-settings.json` |
| Tampilan dan jendela | `native-workspace-state.json`, `native-window-frame.json` |
| Notes | `notes/` |
| File kueri | `queries/<ID koneksi>/` atau folder tertaut |
| Kata sandi SSH | `ssh-passwords/` ([D34](decisions.md#d34-kata-sandi-ssh-disimpan-di-file-lokal), D35) |
| Host SSH yang tidak ditawari simpan | `ssh-ignored.json` ([D48](decisions.md#d48-tawaran-simpan-host-setelah-ssh-manual)) |
| Kata sandi PostgreSQL | `database-passwords.json`, bila diingat ([D32](decisions.md#d32-kata-sandi-postgresql-bisa-diingat-di-file-lokal), D35) |
| API key AI | `ai-keys.json` ([D23](decisions.md#d23-api-key-ai-disimpan-di-file), D35) |

File kredensial berizin `0600` dan berisi teks biasa, jadi bisa ikut sinkronisasi Documents atau backup. Keychain tidak dipakai untuk menyimpannya. Bundle ID aplikasi adalah `dev.rakit.native.dev`. Saat membuka profil normal yang bisa ditulis, RaKit memigrasikan file kredensial dari `~/Library/Application Support/RaKit Native/` bila tersedia ([D35](decisions.md#d35-file-kredensial-berada-di-direktori-profil)).

## Aturan

1. Semua path profil berasal dari `DataDir`.
2. `make run` memakai profil normal. `make run-isolated`, tes, dan benchmark memakai `RAKIT_DATA_DIR` yang absolut dan terisolasi; penjaga menolak symlink atau pengalih menuju profil normal.
3. Sebelum tulisan pertama ke profil normal, settings, shortcut, gambar latar, dan database disalin ke `backups/before-native/`. Bila gagal, profil tetap hanya-baca.
4. Data yang sudah ada di profil harus tetap terbaca. Migrasi SQLite bersifat append-only dan punya jalur kembali yang teruji.

## Perilaku per data

| Data | Perilaku |
| --- | --- |
| `native-settings.json` | Field yang tidak ada di `settings.json`, misalnya `terminal.agentBar` dan `terminal.agentCommands` |
| File SQL | UTF-8 hingga 64 KiB. Draf ditulis setelah 600 ms tanpa perubahan, dengan pemeriksaan revisi. Melepas tautan atau menghapus profil mempertahankan file |
| Layout terminal | Format v1, termasuk layout dengan host SSH. Pane SSH dipulihkan terputus dan host dibaca ulang saat Reconnect. Layout yang gagal dipulihkan tidak ditimpa |

## Pemulihan tampilan

`native-workspace-state.json` berada di root profil dan menyimpan halaman terakhir, direktori kerja terminal lokal, serta posisi tampilan Notes, Database, SSH, Network Tools, Git, Settings, dan pratinjau file lokal. Layout tab dan split terminal disimpan di SQLite. State ditulis secara atomik oleh worker layout.

Untuk setiap terminal, pratinjau lokal menyimpan posisi dan ukuran pane, urutan tab, jalur file, mode Markdown, dan tab yang dipilih. Profil lama yang hanya menyimpan satu file tetap dibuka sebagai satu pane di kanan. File SSH dan isi draf tidak disimpan dalam state tampilan.

Pemulihan membuka kembali rujukan ke file kueri yang sudah disimpan. Tab kueri baru dapat dibuka kembali dalam keadaan kosong. Riwayat undo, isi terminal, isian sensitif, draf editor yang belum disimpan, proses, koneksi, transfer, dan kueri yang sedang berjalan tidak dimulai ulang.

## Hal yang perlu diperhatikan saat dev

- Jalankan satu instance RaKit pada satu waktu. Dua instance pada profil yang sama dapat saling menimpa layout.
- Profil terisolasi menonaktifkan hotkey Quake secara default, menolak setup Codex, dan memberi tanda pada ikon menu bar.
