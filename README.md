# RaKit

Terminal dan perkakas developer untuk macOS, ditulis dengan Rust dan GPUI tanpa WebView. Isinya Terminal, SSH/SFTP, Git, Network Tools, System Monitor, Notes, dan Database (SQLite, PostgreSQL).

RaKit berdiri sendiri. Repo ini mendefinisikan perilaku aplikasi ([D36](docs/decisions.md#d36-rakit-berdiri-sendiri)).

## Menjalankan

| Perintah | Fungsi |
| --- | --- |
| `make run` | Versi dev dengan progres build dan rebuild otomatis, memakai profil normal `~/Documents/RaKit` |
| `make run-isolated` | Versi dev dengan profil terpisah di `target/dev-profile` |
| `make install` | Build release lalu pasang `RaKit.app` ke `/Applications` |
| `make bundle-macos` | Buat `target/release/bundle/RaKit.dmg` |
| `make check`, `make test` | Periksa format dan Clippy, lalu jalankan tes secara terpisah |
| `make clean` | Tampilkan ukuran dan hapus hasil build debug, release, dan agent. Profil dev tetap tersedia |

`make help` menampilkan perintah lainnya. Butuh macOS, SDK macOS, dan Rust sesuai `rust-toolchain.toml`. Gunakan `make doctor` untuk memeriksa toolchain.

## Dokumentasi

| Dokumen | Menjawab |
| --- | --- |
| [Keputusan](docs/decisions.md) | Apa yang sudah dipilih, alasannya, dan kapan dibuka lagi |
| [Roadmap](docs/roadmap.md) | Pekerjaan yang tersisa |
| [Arsitektur](docs/architecture.md) | Batas crate, alur data, thread, dan aturan kepemilikan |
| [Desain](docs/design.md) | Rupa aplikasi |
| [Fitur](docs/features.md) | Cakupan fitur dan status verifikasinya |
| [Data](docs/data.md) | Lokasi data, kredensial, dan profil dev |
| [Benchmark](docs/benchmark.md) | Cara mengukur performa dan syarat lulus |
| [Asal kode](docs/reuse.md) | Kode yang berasal dari proyek lain |
| [Riset](docs/research.md) | Catatan pemilihan framework (arsip) |

Satu informasi punya satu tempat. Bila dokumen bertentangan, [keputusan](docs/decisions.md) yang berlaku.
