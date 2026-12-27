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
