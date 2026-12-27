# Riset framework

Arsip. "RaKit" di dokumen ini berarti versi Tauri lama, dan "rakit-rs" aplikasi yang sekarang bernama RaKit.

Dilakukan 24 Desember 2026. Kesimpulannya ada di [D1](decisions.md): GPUI. Angka proyek (bintang, rilis, issue) berubah cepat; anggap sebagai potret tanggal itu.

## Perbandingan

| | CPUI 0.4.3 | GPUI 0.3.0 + GPUI Kit 1.1.0 |
| --- | --- | --- |
| Asal | DEEIX-AI, bukan fork GPUI | Zed Industries; Kit dari Longbridge |
| Render | CPU, immediate mode, IOSurface | GPU lewat Metal, retained element |
| Umur dan pemakaian | Sekitar 4 minggu; dipakai editor Winc | Dipakai Zed |
| Kontributor | Satu orang dominan (189 commit, berikutnya 23) | Tim Zed dan komunitas |
| Stabilitas API | Sering berubah | Pra-1.0, sekitar 45 catatan perubahan menunggu di `main` |
| Rust minimum | 1.89 | 1.100 (gagal di 1.99.1: `drop_guard` belum stabil) |
| Lisensi | Apache-2.0 | Apache-2.0 |
| API sel terminal | Ada, khusus (`cell_ascii_run`, ligatur) | Tidak khusus; `shape_line` dengan lebar sel tetap |
| Editor kode | Tidak ada, hanya textarea dengan sorotan | Ada, dengan tree-sitter dan completion |
| Tab, split, dock | Split saja | Dock dengan layout yang bisa disimpan |
| Tabel virtual | Ada | Ada |
| Markdown | Tidak ada; Winc membuat sendiri | Ada |
| Panel non-activating untuk Quake | Tidak ada | Ada (`WindowKind::PopUp`) |
| Blur jendela | Tidak ada | Ada |
| Tray, hotkey global | Ada (`cpui-desktop`) | Tidak ada, perlu adapter |
| Tes UI tanpa jendela | Ada (`cpui-test`) | Ada (`test-support`) |

## Spike di mesin ini

Dua aplikasi kecil dengan mesin terminal yang sama: 9 grid `alacritty_terminal` 74 × 22, masing-masing terisi 10.000 baris, dengan 4 pane terlihat di jendela 1200 × 740. MacBook Pro M1 8 GB, layar 60 Hz, build release Rust 1.100. Urutan C-G-G-C-C-G, tiga run per aplikasi. Nilainya median.

| Fase | | CPUI | GPUI |
| --- | --- | ---: | ---: |
| Diam | Footprint | 191 MB | 229 MB |
| | CPU, satu core | 0,0% | 0,3% |
| 4 pane mencetak output, 5 baris per frame | Footprint | 218 MB | 236 MB |
| | CPU | 41% | 27% |
| | Interval frame p95 | 17,7 ms | 17,2 ms |
| Mengetik di satu pane | CPU | 26% | 24% |
| | Interval frame p95 | 17,3 ms | 17,1 ms |
| Scroll satu pane, 3 baris per frame | CPU | 26% | 26% |
| | Interval frame p95 | 17,2 ms | 17,2 ms |
| Sepanjang run | Footprint puncak | 218 MB | 242 MB |
| | Ukuran binary | 4,4 MB | 7,2 MB |

Keduanya bertahan di 60 fps. CPU `WindowServer` juga mirip, 42–48% untuk keduanya saat aktif.

### Yang menentukan memori adalah grid

Grid yang sama tanpa UI sudah memakan 161 MB. Jadi di luar grid, CPUI memakai sekitar 30 MB saat diam dan GPUI 68 MB.

| 9 grid | Memori |
| --- | ---: |
| 74 kolom, 10.000 baris | 161 MB |
| 120 kolom, 10.000 baris | 287 MB |
| 120 kolom, 20.000 baris (default RaKit) | 572 MB |

Isi baris tidak berpengaruh: 10 atau 70 karakter per baris memberi angka yang sama. Karena itu scrollback menjadi [keputusan tersendiri](decisions.md).

### Batas spike

- Output dibuat di dalam proses. Tidak ada PTY, shell, atau trackpad.
- Interval frame dihitung di dalam aplikasi, bukan di layar. **Latensi tombol ke piksel belum diukur.**
- Kode gambar di kedua spike belum dioptimalkan, jadi selisih CPU bisa berubah.
- Layar 60 Hz tidak bisa menunjukkan masalah di 120 Hz.
- Belum ada perbandingan langsung dengan RaKit.

### GPUI Kit

Contoh bawaan Kit 1.1.0, build release, satu kali jalan, dibaca 8 detik setelah dibuka tanpa interaksi.

| Contoh | Footprint | Binary setelah strip |
| --- | ---: | ---: |
| `hello_world` | 44 MB | 53 MB |
| Editor kode | 91 MB | 81 MB |
| Dock dengan beberapa panel | 105 MB | 77 MB |

Jadi UI lengkap dengan Kit kira-kira 90–105 MB sebelum isi grid. Binary-nya lebih besar dari bundle RaKit (39 MB); pada `hello_world`, 38 MB di antaranya data konstan, bukan kode. Fase 0 perlu memeriksa apa isinya dan mana yang bisa dibuang lewat feature flag. Build pertama ketiga contoh butuh 11 menit di mesin ini.

## Winc sebagai acuan

[Winc](https://github.com/DEEIX-AI/Winc) adalah editor kode dari pembuat CPUI, dengan terminal, Git, SSH, dan Markdown. Ia menjadi acuan rupa RaKit, lihat [desain](design.md).

- Ia membuktikan CPUI sanggup menjalankan aplikasi besar. Vendor mengklaim 95 ms sampai frame pertama, 35 MB dengan file 100 MB terbuka, dan binary 7,83 MB. Klaim ini belum diuji di sini.
- Editor, Markdown, dan diff-nya berada di crate Winc sendiri yang berlisensi GPL-3.0, bukan di CPUI. Memilih CPUI tidak membuat bagian itu ikut didapat.
- Rupanya tersusun dari kartu, radius, dan warna, yang semuanya bisa dibuat di GPUI.

## Keadaan RaKit sekarang

Satu pengamatan pada RaKit yang sedang dipakai, sekitar dua jam setelah dibuka, dengan satu sesi SSH. Ini bukan pengukuran terkontrol.

| Proses | `phys_footprint` |
| --- | ---: |
| rakit | 106 MB |
| WebKit WebContent | 306 MB |
| WebKit GPU | 48 MB |
| WebKit Networking | 7 MB |
| **Total** | **466 MB** |

WebKit memakai 77% dari total, dan itulah bagian yang hilang dengan UI native. Prototype AppKit/Metal lama mencatat RSS puncak 151–161 MiB untuk proses utama dengan 16 PTY; metodenya berbeda, jadi tidak bisa dibandingkan langsung.

## Risiko GPUI

| Risiko | Sumber | Diuji di |
| --- | --- | --- |
| Latensi tombol ke layar +18 ms di 120 Hz, masih terbuka | [#209](https://github.com/zed-industries/gpui/issues/209), [#682](https://github.com/zed-industries/gpui/issues/682) | Fase 0; layar 120 Hz bila ada |
| Posisi kandidat IME salah di terminal | [#165](https://github.com/zed-industries/gpui/issues/165) | Fase 0 |
| Crash dengan Google Japanese Input | [#160](https://github.com/zed-industries/gpui/issues/160) | Fase 0 |
| IME di panel non-activating | [#134](https://github.com/zed-industries/gpui/issues/134) | Fase 2, sebelum Quake |
| API berubah sebelum 1.0 | Catatan rilis | Versi dikunci, naik terjadwal |
| Kit tertinggal dari GPUI | Kit mengunci `gpui = 0.3.0` | Saat menaikkan versi |

## Alternatif lain

| Alternatif | Alasan tidak dipilih |
| --- | --- |
| Fork komunitas `gpui-ce` | Lebih kecil, dan GPUI Kit mengikuti versi resmi |
| `gpui-terminal` 0.1 | Kecil dan lama; mesin terminal RaKit lebih lengkap |
| AppKit/Metal langsung | Sudah pernah dicoba di RaKit; semua komponen UI harus dibuat sendiri |
| Menyalin dari Winc | GPL-3.0; hanya boleh diamati |

## Sumber

- CPUI: [repo](https://github.com/DEEIX-AI/cpui), [situs](https://cpui.io), [Winc](https://github.com/DEEIX-AI/Winc). Klaim vendor: 28 MB saat diam di jendela 800 × 600, diukur di M4 Pro. Perbandingannya memakai GPUI 0.2.2 dan tidak bisa diulang.
- GPUI: [repo](https://github.com/zed-industries/gpui), [GPUI Kit](https://github.com/longbridge/gpui-kit), [Zed 120 fps](https://zed.dev/blog/120fps).
- Latensi terminal: [Dan Luu](https://danluu.com/term-latency/).
- RaKit: kode dan `docs/` di repo lama, serta pilot GPUI Local Ports di cabang `experiment/local-ports-gpui` (`07a1ee22`).
