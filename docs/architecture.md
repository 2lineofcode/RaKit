# Arsitektur

Satu proses native. UI memanggil service Rust secara langsung, tanpa IPC, JavaScript, atau WebView.

```text
rakit-app (GPUI)        jendela, tab, split, composer, renderer, shortcut
   │  panggilan method        ▲  event berbatas + nomor revisi
   ▼                          │
rakit-terminal          PTY, integrasi shell, grid, blok, workspace
rakit-ssh  rakit-network  rakit-notes  rakit-database     (fase berikutnya)
   │
   ▼
rakit-core              DataDir, SQLite, settings, child process, validasi
rakit-platform          notifikasi, hotkey, dialog, Quake (AppKit)
```

## Crate

| Crate | Dibuat di | Boleh bergantung pada |
| --- | --- | --- |
| `rakit-core` | Fase 0 | – |
| `rakit-terminal` | Fase 0 | core |
| `rakit-app` | Fase 0 | semua, dan satu-satunya yang memakai GPUI |
| `rakit-platform` | Saat adapter macOS pertama dibutuhkan | core |
| `rakit-ssh`, `rakit-network`, `rakit-notes`, `rakit-database` | Fase masing-masing | core, platform; `ssh` juga terminal |

Crate dibuat saat ada isinya. Crate fitur tidak saling bergantung; penggabungan lintas fitur terjadi di `rakit-app`.

## Alur Terminal

Prototipe satu pane memakai satu worker untuk pembacaan PTY dan parsing ([D10](decisions.md#d10-satu-worker-pty-untuk-prototipe-satu-pane)). Diagram berikut menggambarkan jalur bila pembaca dan parser dipisah.

```text
shell ─► PTY ─► thread pembaca ─► antrean berbatas ─► worker sesi ─► grid
                                                        │            │ revisi++
                              balasan DSR/DA/OSC ◄──────┘            ▼
tombol ─► rakit-app ─► antrean tulis berurutan ─► PTY     bangunkan UI ≤ 1×/frame
                                                                     │
                                        piksel ◄─ canvas GPUI ◄─ snapshot baris terlihat
```

1. **Pembaca** hanya membaca byte. Bila antrean penuh, ia berhenti membaca sehingga program di PTY ikut tertahan. Output tidak pernah dibuang.
2. **Worker sesi** adalah satu-satunya penulis grid. Ia mem-parse per potongan dan melepas kunci di antaranya, supaya UI tidak menunggu output panjang.
3. **Revisi** naik setiap grid berubah. Permintaan gambar ulang digabung, dan pane tersembunyi tidak meminta gambar.
4. **Snapshot** berisi baris yang terlihat saja. UI memegang kunci selama menyalin, bukan selama menggambar. Baris yang tidak berubah memakai hasil shaping sebelumnya.
5. **Input** masuk ke satu antrean per sesi, sehingga urutannya tetap. Penulisan yang terputus tidak diulang.

Perilaku RaKit yang ikut dibawa: penahan 24 ms untuk gambar ulang baris prompt, resize setelah ukuran stabil, dan scroll yang tidak melompat saat output baru masuk.

### Scrollback

Scrollback menyimpan 64 baris riwayat terakhir sebagai sel langsung, dan mengarsipkan baris dingin di ring buffer yang sama ([D12](decisions.md#d12-baris-dingin-alacritty-disimpan-padat-di-dalam-grid)). Renderer membaca snapshot melalui `rakit-terminal`. Grid tetap menangani reflow, seleksi, dan pencarian.

### Batas

| Sumber daya | Batas |
| --- | --- |
| Pane | 4 per tab, 16 total |
| Scrollback | 100–20.000 baris per pane |
| Antrean output | Berbatas byte per sesi; angkanya ditetapkan dari profil Fase 0 |
| Gambar ulang | Satu per refresh layar; nol saat diam selain kedip kursor |

## Thread

| Thread | Isi | Larangan |
| --- | --- | --- |
| Utama | GPUI, AppKit, state tampilan | I/O file, SQLite, DNS, menunggu child |
| Per sesi PTY | Satu worker di prototipe, dengan pembaca terpisah bila diperlukan | Menyentuh tipe GPUI |
| Runtime Tokio | SSH, jaringan, database | Pekerjaan CPU panjang |
| Blocking pool | SQLite, file, Git | – |

Runtime Tokio dibuat saat fitur pertama membutuhkannya. Fase 0 dan 1 cukup dengan thread biasa.

## Kepemilikan dan cleanup

- Setiap child, worker, dan sesi punya satu pemilik. Menutup pemilik akan membatalkan pekerjaan, mengirim sinyal ke process group, lalu menunggu dengan batas waktu.
- Menutup tab, menutup jendela, dan keluar aplikasi memakai jalur cleanup yang sama.
- Hasil async membawa ID permintaan. Hasil untuk pane atau permintaan yang sudah tidak ada akan dibuang.
- State tampilan (`Entity` GPUI) hanya memegang ID dan handle. Sesi tidak ikut mati karena view digambar ulang.

## State dan penyimpanan

| State | Pemilik | Disimpan |
| --- | --- | --- |
| Grid, blok, proses | `rakit-terminal` | Tidak |
| Tab, split, fokus, draft | `rakit-app` | Layout saja |
| Settings, shortcut | `rakit-core` | JSON, tulis atomik |
| History, host, koneksi | Crate fitur | SQLite, migrasi append-only |
| Kredensial yang disimpan | `rakit-app` | File lokal yang hanya dapat dibaca akun pemilik |

Output terminal, secret, dan prompt agent tidak pernah masuk log atau disk. Path selalu berasal dari `DataDir` ([data](data.md)).

## Integrasi macOS

| Kebutuhan | Cara |
| --- | --- |
| Quake | jendela utama ditukar ke `GPUIPanel` non-activating saat tampil (D27); IME-nya perlu diuji, lihat risiko di [riset](research.md) |
| Hotkey global | Adapter macOS dengan `global-hotkey` |
| Menu bar | `NSStatusItem` dan menu klik kanan di `rakit-platform`; popup GPUI dirender dari snapshot `rakit-network` |
| Blur, menu native, notifikasi | API GPUI |
| Askpass SSH | Binary yang sama dengan mode helper, diperiksa di `main` sebelum GPUI dimulai |
| Rumus dan Mermaid di preview Terminal | RaTeX dengan font KaTeX dan mermaid-rs-renderer di worker, gambar di memori |
| Rumus dan Mermaid di Notes | Diverifikasi pada Fase 5 dengan perender Terminal sebagai kandidat |

Swift hanya dipakai bila API Apple tidak bisa dijangkau dari Rust.

## Toolchain

Rust 1.100.0 dikunci di `rust-toolchain.toml`. GPUI, `gpui_platform`, dan GPUI Kit dikunci di versi persis dan dinaikkan bersama dalam satu commit. Shader dikompilasi saat runtime (`runtime_shaders`), sehingga Metal Toolchain Xcode tidak wajib.
