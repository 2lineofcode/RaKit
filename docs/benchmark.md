# Protokol benchmark

Benchmark dijalankan sebelum rilis. Pembandingnya angka RaKit sendiri, bukan aplikasi lain ([D36](decisions.md#d36-rakit-berdiri-sendiri)).

## Yang diukur

Build release RaKit dengan commit dicatat. Hitung aplikasi dan helper miliknya; shell dan program di dalam PTY tidak dihitung.

## Kondisi

- Mesin yang sama: MacBook Pro M1, RAM 8 GB, layar internal 60 Hz, daya AC, thermal `nominal`.
- Jendela 1040 × 738 pt, terlihat penuh dan di depan, di Space yang sama.
- Font dan ukuran sama, line height 1×, scrollback 20.000 baris, opacity 100%, blur 0, background Terminal Off, AI Off, menu bar Off.
- Profil data terisolasi lewat `RAKIT_DATA_DIR` sementara.
- Satu aplikasi berjalan pada satu waktu, minimal tiga run. Laporkan median dan rentang.

## Skenario

| ID | Isi | Yang diukur |
| --- | --- | --- |
| S0 | Baru dibuka, satu tab, diam 30 detik | Waktu sampai prompt siap, footprint, CPU |
| S1 | 6 tab; tab aktif berisi 4 split, total 9 PTY; semua scrollback terisi; diam | Footprint total, CPU idle, frame saat idle |
| S2 | S1 + 4 split aktif mencetak output 1.200 baris/detik | CPU, footprint puncak, interval frame |
| S3 | Output panjang: 120.000 baris ASCII, 100.000 ANSI, 100.000 Unicode, `tree` 76.800 file | Durasi, CPU-detik, footprint puncak, baris terakhir tampil |
| S4 | Mengetik 100 karakter di composer dan 100 di TUI, saat diam dan saat split lain mencetak output | Latensi tombol ke piksel p50/p95 |
| S5 | Scroll 20.000 baris, trackpad dan loncat halaman, saat diam dan saat split lain mencetak output | Interval frame p50/p95/p99, frame terlewat |
| S6 | Pindah tab 60×, geser pembatas split, resize jendela | Waktu sampai frame akhir yang benar p50/p95 |
| S7 | Buka lalu tutup 30 tab | Footprint kembali ke S1 ±10%, tidak ada proses yatim |

## Cara mengukur

- **Footprint:** `phys_footprint` lewat `footprint -p` untuk semua proses terkait, bukan RSS. RSS tidak menghitung memori GPU/IOSurface dengan benar dan mengabaikan memori terkompresi.
- **CPU:** selisih waktu CPU `proc_pid_rusage` semua proses, dilaporkan sebagai persen satu core. `WindowServer` dilaporkan terpisah sebagai informasi.
- **Latensi:** kirim tombol dengan `CGEventPostToPid`, lalu catat perubahan piksel pertama dengan ScreenCaptureKit. Metode ini dipakai di [laporan latensi GPUI](https://github.com/zed-industries/gpui/issues/209). Perlu izin Accessibility dan Screen Recording.
- **Scroll:** ScreenCaptureKit. Penghitung frame internal hanya dipakai untuk diagnosis.
- **Output:** jalankan [fixture PTY](../scripts/terminal-fixture) dengan argumen `ascii`, `ansi`, dan `unicode`. Periksa penanda `RAKIT_FIXTURE_END` di layar.

**Grid dan UI dipisah.** Catat juga perkiraan memori grid pada S1. Pada 20.000 baris, grid bisa lebih besar daripada seluruh UI ([D3](decisions.md)), sehingga footprint total saja tidak menunjukkan penyebabnya. Catat jumlah kolom tiap pane.

ScreenCaptureKit hanya melihat frame yang dikirim ke compositor. Hasilnya sah untuk perbandingan antar-commit, bukan sebagai angka latensi absolut sampai cahaya layar.

## Syarat lulus

Ambang relatif terhadap aplikasi lama ([D9](decisions.md#d9-status-bar-terminal-dan-ambang-benchmark-disetujui)) tidak berlaku lagi. Yang tetap:

| Metrik | Lulus bila |
| --- | --- |
| CPU idle S1 | ≤ 1% satu core |
| Scroll S5 p95 | ≤ 17,5 ms |
| S7 | Lulus sesuai tabel skenario |

Ambang angka untuk footprint, latensi, dan throughput belum ditetapkan. Tetapkan dari pengukuran pertama, lalu catat sebagai keputusan.

## Hasil

Pengukuran resmi ditunda. Fixture satu pane, harness ScreenCaptureKit, dan alat ukur scrollback sudah disiapkan. Hasil pilot dipakai untuk memeriksa alat ukur. Angka spike framework ada di [riset](research.md).

### Pilot Linux, 29 Desember 2026

Build release `5f4e1ca` dan commit yang sama dengan perubahan lokal pada worker PTY, decoder shell, dan arsip grid. Mesin i7-12700KF, Linux x86_64, XRDP X11 50 Hz, jendela 1040 × 709 piksel, DejaVu Sans Mono 13, profil sementara baru per run, kedip kursor dan background mati. Penggerak uji sementara mengirim input XTest dan membaca piksel jendela lewat XGetImage setiap sekitar 4 ms. CPU dihitung dari selisih waktu user dan kernel di `/proc` untuk aplikasi beserta helper, di luar shell dan program PTY.

Hasil build lokal sebelum optimasi terakhir untuk baris pendek, median tiga run dan rentang dalam kurung. Latensi dihitung hingga perubahan piksel pertama. Angka scroll mengukur respons per input. Interval antarframe, frame terlewat, trackpad, dan `phys_footprint` masih perlu diukur di Mac.

| Skenario | Hasil |
| --- | --- |
| S0, jendela terdeteksi dan skrip startup zsh mencapai penanda | 368 ms (367–381) |
| S0, idle 30 detik | 0,83% (0,67–0,87) satu core |
| S1, idle 30 detik, 6 tab dan 9 PTY setelah 20.500 baris per pane | 0,93% (0,90–0,93) satu core |
| S3, waktu dari Enter hingga bidang warna setelah output `tree` 76.800 file | 193 ms (191–206) |
| S4, p95 untuk 100 tombol di composer, diam / split lain aktif | 22,3 ms (22,0–22,3) / 23,7 ms (23,6–24,5) |
| S4, p95 untuk 100 tombol di TUI, diam / split lain aktif | 22,2 ms (22,2–22,3) / 22,5 ms (22,4–22,8) |
| S5, p95 untuk 60 langkah roda mouse saat diam / Shift+PageUp saat split lain aktif | 22,3 ms (21,6–22,3) / 24,3 ms (23,2–24,3) |
| S6, p95 untuk 60 perpindahan tab | 21,9 ms (21,8–22,7) |
| S7, 30 kali buka dan tutup tab | Daftar PID anak kembali ke sembilan PID awal setiap kali |

Pada S6, empat resize jendela dan satu geseran pembatas per run mengubah jumlah kolom PTY. Waktu sampai frame akhir yang benar belum diverifikasi. Pada S7, pemulihan memori belum diverifikasi. Hasil pilot ini belum menentukan kelulusan rilis.

#### Perbandingan dengan build akhir

Sebagian baseline awal bertepatan dengan kompilasi. Tabel ini memakai pengukuran ulang tanpa kompilasi. Baseline diambil bergantian dengan build sementara, kemudian build akhir diuji tiga kali dengan prosedur yang sama. Tiap run S3 memakai median tiga eksekusi per fixture, dari Enter hingga bidang warna setelah fixture selesai. Tabel menunjukkan median dan rentang tiga run per build.

| Metrik | 5f4e1ca | Dengan perubahan lokal akhir |
| --- | --- | --- |
| S1, CPU idle selama 12 detik (% satu core) | 1,25 (1,25–1,33) | 1,00 (0,92–1,00) |
| S2, CPU selama 5 detik, 4 split × 1.200 baris/detik (% satu core) | 36,73 (34,93–38,17) | 35,36 (33,34–35,74) |
| S3, ASCII 120.000 baris (ms) | 170,1 (167,2–182,0) | 186,8 (184,3–187,9) |
| S3, ANSI 100.000 baris (ms) | 153,7 (153,0–177,8) | 140,8 (139,5–174,0) |
| S3, Unicode 100.000 baris (ms) | 207,2 (206,7–209,6) | 165,2 (152,1–174,2) |

ASCII lebih lambat pada pengukuran bebas di atas. Untuk menguji pengaruh penjadwalan, worker PTY juga dijalankan di CPU logis 2 dengan urutan awal, akhir, akhir, awal, awal, akhir dan delapan eksekusi per run. Median waktu tampil berubah dari 182,6 ms (170,6–188,3) menjadi 179,2 ms (170,3–181,1). Median waktu CPU worker dari `/proc/<pid>/task/<tid>/schedstat` turun dari 149,9 menjadi 143,6 ms. Dampak pada waktu tampil ASCII belum konsisten.

### Pilot nonterminal Linux, 29 Desember 2026

Dua build release berbasis `5f4e1ca` dengan optimasi terminal lokal di atas. Build akhir juga memuat grid virtual Host SSH dan pencarian rentang Markdown Notes. Layar virtual Xvfb 1440 × 900, xfwm4 tanpa compositor, jendela 1040 × 738. Setiap run memakai profil baru berisi 500 host sintetis, 200 catatan dan satu tabel SQLite 100.000 baris. Penggerak sementara mengirim input XTest dan memeriksa perubahan piksel di area tujuan lewat XGetImage tiap sekitar 4 ms.

Angka dalam ms, median tiga run dengan rentang antarrun dalam kurung. Untuk scroll, tiap run memakai median 24 langkah roda mouse. Respons dihitung sampai perubahan piksel pertama. Pencarian mengirim empat digit untuk menyisakan satu host. Waktu tersebut mencakup respons awal filter. Sebagian pengukuran awal bertepatan dengan kompilasi. Tiga run akhir dijalankan setelah build dan tes selesai.

| Interaksi | Awal | Akhir |
| --- | --- | --- |
| Scroll grid Host SSH | 64,3 (47,9–64,8) | 16,2 (14,5–17,7) |
| Filter Host SSH | 140,5 (115,4–151,3) | 18,2 (17,9–27,2) |
| Buka catatan 3.500 butir, sekitar 56 KB | 136,0 (134,1–137,0) | 95,1 (92,1–95,7) |
| Scroll isi catatan panjang | 81,0 (81,0–81,2) | 32,8 (31,3–34,3) |
| Scroll daftar Notes saat catatan panjang terbuka | 81,0 (79,8–81,0) | 34,3 (32,7–34,7) |
| SQLite, klik ganda tabel hingga area hasil berubah, halaman 100 baris | 62,9 (58,4–67,6) | 59,2 (58,0–66,9) |
| Scroll hasil SQLite | 15,2 (15,1–17,2) | 15,3 (15,2–15,6) |

Pada build akhir, respons awal Network Tools 14,1 ms (10,6–20,8), Local Ports 13,2 ms (8,8–17,3), System Monitor 18,1 ms (13,7–20,5), dan Settings 18,8 ms (14,7–29,1). Saat System Monitor terbuka, CPU aplikasi dan helper yang teramati di `/proc` selama lima detik mencapai 2,6% satu core (2,6–3,0%). Proses singkat di antara sampel dapat terlewat. Waktu penyelesaian pengambilan data jaringan belum diukur.

Editor Notes masih menata seluruh baris. Pada catatan panjang, scroll masih membutuhkan sekitar dua kali waktu scroll tabel SQLite. Pengukuran ini terbatas pada interaksi lokal di Linux. Koneksi SSH, SFTP, PostgreSQL, AI, dan `phys_footprint` macOS belum diuji.
