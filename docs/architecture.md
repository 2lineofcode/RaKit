# Arsitektur

Satu proses native. UI memanggil service Rust secara langsung, tanpa IPC, JavaScript, atau WebView.

```text
rakit-app (GPUI)        jendela, tab, split, composer, renderer, shortcut
   │  panggilan method        ▲  event berbatas + nomor revisi
   ▼                          │
rakit-terminal  rakit-ssh  rakit-network
   │
   ▼
rakit-core              DataDir, SQLite, settings, Notes, Database, validasi
rakit-platform          status item menu bar (AppKit)
```

## Crate

| Crate | Isi | Boleh bergantung pada |
| --- | --- | --- |
| `rakit-core` | DataDir, settings, SQLite, Notes, Database, validasi | – |
| `rakit-terminal` | PTY, grid, shell, completion, Git, Explorer, AI | core |
| `rakit-ssh` | SFTP dan port forwarding | core, terminal |
| `rakit-network` | Network Tools dan System Monitor | core |
| `rakit-platform` | Status item menu bar (AppKit) | – |
| `rakit-app` | UI | semua, dan satu-satunya yang memakai GPUI |

Crate fitur tidak saling bergantung, kecuali `ssh` pada `terminal`; penggabungan lintas fitur terjadi di `rakit-app`.

## Alur Terminal

Setiap sesi aktif memiliki satu worker `rakit-pty` yang membaca PTY, menjalankan parser, dan menulis input.

```text
shell ◄──────► PTY ◄──────► worker sesi ──► grid
                               ▲              │
                               │              ▼
tombol ─► rakit-app ─► antrean input    sinyal perubahan
                                              │
                  canvas GPUI ◄── snapshot baris terlihat
```

1. **Worker sesi** membaca dan memproses output per potongan dengan buffer tetap. Kunci grid dilepas di antara potongan.
2. **Sinyal perubahan** digabung dalam kanal berkapasitas satu. Isi grid tetap dapat dibaca setelah beberapa perubahan digabung.
3. **Snapshot** berisi baris yang terlihat. UI melepas kunci grid sebelum menggambar.
4. **Input** masuk ke satu antrean per sesi sehingga urutannya tetap. Worker melanjutkan penulisan parsial dari byte yang belum terkirim.

Perilaku tampilan: penahan 24 ms untuk gambar ulang baris prompt, resize setelah ukuran stabil, dan scroll yang tidak melompat saat output baru masuk.

### Scrollback

Scrollback menyimpan 64 baris riwayat terakhir sebagai sel langsung, dan mengarsipkan baris dingin di ring buffer yang sama ([D12](decisions.md#d12-baris-dingin-alacritty-disimpan-padat-di-dalam-grid)). Renderer membaca snapshot melalui `rakit-terminal`. Grid tetap menangani reflow, seleksi, dan pencarian.

### Batas

| Sumber daya | Batas |
| --- | --- |
| Pane | 4 per tab, 16 total |
| Scrollback | 100–20.000 baris per pane |
| Antrean input | 64 pesan per sesi, masing-masing hingga 64 KiB untuk input teks |
| Gambar ulang | Satu per refresh layar; nol saat diam selain kedip kursor |

## Thread

| Thread | Isi | Larangan |
| --- | --- | --- |
| Utama | GPUI, AppKit, state tampilan | I/O file, SQLite, DNS, menunggu child |
| Per sesi PTY | Satu worker per sesi aktif | Menyentuh tipe GPUI |
| Runtime Tokio | SSH, jaringan, database | Pekerjaan CPU panjang |
| Blocking pool | SQLite, file, Git | – |

## Kepemilikan dan cleanup

- Setiap child, worker, dan sesi punya satu pemilik. Menutup pemilik akan membatalkan pekerjaan, mengirim sinyal ke process group, lalu menunggu dengan batas waktu.
- Menutup tab, menutup jendela, dan keluar aplikasi memakai jalur cleanup yang sama.
- Hasil async membawa ID permintaan. Hasil untuk pane atau permintaan yang sudah tidak ada akan dibuang.
- State tampilan (`Entity` GPUI) hanya memegang ID dan handle. Sesi tidak ikut mati karena view digambar ulang.

## State dan penyimpanan

| State | Pemilik | Disimpan |
| --- | --- | --- |
| Grid, blok, proses | `rakit-terminal` | Tidak |
| Tab, split, fokus, draft | `rakit-app` | Layout dan state tampilan sesuai [data](data.md) |
| Settings, shortcut | `rakit-core` | JSON, tulis atomik |
| History, host, koneksi | Crate fitur | SQLite, migrasi append-only |
| Kredensial yang disimpan | `rakit-app` | File lokal yang hanya dapat dibaca akun pemilik |

Output terminal, secret, dan prompt agent tidak pernah masuk log atau disk. Path selalu berasal dari `DataDir` ([data](data.md)).

## Integrasi macOS

| Kebutuhan | Cara |
| --- | --- |
| Quake | jendela utama ditukar ke `GPUIPanel` non-activating saat tampil (D27); IME-nya perlu diuji, lihat risiko di [riset](research.md) |
| Hotkey global | Crate `global-hotkey` di `rakit-app` |
| Menu bar | `NSStatusItem` dan menu klik kanan di `rakit-platform`; popup GPUI dirender dari snapshot `rakit-network` |
| Blur, menu native, notifikasi | API GPUI |
| Askpass SSH | Binary yang sama dengan mode helper, diperiksa di `main` sebelum GPUI dimulai |

Swift hanya dipakai bila API Apple tidak bisa dijangkau dari Rust.

## Toolchain

Rust 1.100.0 dikunci di `rust-toolchain.toml`. GPUI, `gpui_platform`, dan GPUI Kit dikunci di versi persis dan dinaikkan bersama dalam satu commit. Shader dikompilasi saat runtime (`runtime_shaders`), sehingga Metal Toolchain Xcode tidak wajib.
