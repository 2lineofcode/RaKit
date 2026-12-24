# RaKit Native

Penulisan ulang [RaKit](/Users/adit/Workspaces/@personal/RaKit) sebagai aplikasi macOS native dengan Rust dan GPUI, tanpa WebView. Target akhirnya seluruh fitur RaKit, dimulai dari Terminal.

**Porting Terminal inti sedang berjalan.** Jalankan versi dev dengan `make run` (profil terpisah di `target/dev-profile`); `make help` menampilkan perintah lain. Urutan porting dan validasi ada di [roadmap](docs/roadmap.md).

## Dokumentasi

| Dokumen | Menjawab |
| --- | --- |
| [Keputusan](docs/decisions.md) | Apa yang sudah dipilih, alasannya, dan kapan dibuka lagi |
| [Roadmap](docs/roadmap.md) | Urutan kerja dan syarat selesai tiap fase |
| [Arsitektur](docs/architecture.md) | Batas crate, alur data, thread, dan aturan kepemilikan |
| [Desain](docs/design.md) | Rupa aplikasi, dengan Winc sebagai acuan |
| [Fitur](docs/features.md) | Definisi "seluruh fitur RaKit" dan statusnya |
| [Benchmark](docs/benchmark.md) | Cara membandingkan dengan RaKit dan syarat lulus |
| [Pakai ulang](docs/reuse.md) | Kode Rust lama yang dibawa dan cara melepasnya dari Tauri |
| [Data](docs/data.md) | Isolasi data dev, Keychain, impor, dan cutover |
| [Riset](docs/research.md) | Perbandingan CPUI dan GPUI, angka spike, sumber |

Satu informasi punya satu tempat. Bila dokumen bertentangan, [keputusan](docs/decisions.md) yang berlaku.
