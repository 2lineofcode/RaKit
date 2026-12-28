# RaKit

Terminal dan perkakas developer untuk macOS dan Linux (eksperimental), ditulis dengan Rust dan GPUI tanpa WebView. Isinya Terminal, SSH/SFTP, Git, Network Tools, System Monitor, Notes, dan Database (SQLite, PostgreSQL).

RaKit berdiri sendiri. Repo ini mendefinisikan perilaku aplikasi ([D36](docs/decisions.md#d36-rakit-berdiri-sendiri)).

## Menjalankan di Linux

Gunakan Rust sesuai `rust-toolchain.toml`, sesi grafis X11 atau Wayland, serta driver Vulkan. Pada Ubuntu, pasang dependensi berikut.

```sh
sudo apt install build-essential python3 dpkg-dev procps pkg-config libssl-dev libbsd-dev libfontconfig1-dev \
  libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev libvulkan1 \
  zsh git openssh-client openssh-sftp-server x11-utils xdg-utils libglib2.0-bin \
  iproute2 iputils-ping traceroute lsof libnotify-bin
make run-isolated
```

| Perintah | Fungsi |
| --- | --- |
| `make doctor` | Periksa toolchain, pustaka build dan alat desktop |
| `make deps` | Unduh crate sesuai Cargo.lock |
| `make run` | Jalankan dengan profil normal di `~/Documents/RaKit` |
| `make run-isolated` | Jalankan dengan profil terpisah di `target/dev-profile` |
| `make build` | Hasilkan `target/agent/release/rakit-app` |
| `make install` | Pasang biner, ikon dan pintasan di `~/.local`. Gunakan `INSTALL_DIR=/path/absolut` untuk mengganti prefiks |
| `make bundle-linux` | Buat paket Debian di `target/agent/release/bundle` |
| `make check` | Periksa format dan Clippy |
| `make test` | Uji instalasi, pembersihan dan workspace Rust dengan profil sementara |
| `make clean` | Bersihkan build Linux tanpa menghapus profil dev |

Jika terminal tidak memiliki `DISPLAY` atau `WAYLAND_DISPLAY`, peluncur memilih satu sesi X11 milik pengguna yang dapat diakses. Jika hanya satu sesi memiliki jendela aktif, peluncur memilih sesi tersebut. Jika masih ambigu, pilih nomor desktop di terminal interaktif atau tentukan langsung dengan `DISPLAY=:10 make run`.

Kedua perintah dev memantau perubahan setiap dua detik. Build yang berhasil membuka ulang aplikasi. Jika build gagal, versi sebelumnya tetap berjalan. Tekan Ctrl+C di terminal peluncur untuk menghentikan pemantau dan aplikasi.

Pengaturan **General → System Tray** memerlukan desktop yang mendukung StatusNotifier. **Terminal → Quake** memakai hotkey global X11 dan secara bawaan nonaktif pada profil terisolasi. Di Wayland, aktifkan Quake secara manual jika desktop menyediakan portal GlobalShortcuts. Penempatan jendela mengikuti kompositor Wayland. Blur membutuhkan jendela transparan dan dukungan kompositor. Jika paket Traceroute tidak tersedia secara sistem, RaKit juga mencari `~/.local/bin/traceroute`.

Terminal lokal memerlukan `/bin/zsh`. Tombol Super menggantikan Command. Di terminal, Ctrl+Shift+C dan Ctrl+Shift+V juga bisa digunakan untuk menyalin dan menempel. Lihat [status Linux](docs/features.md#linux) untuk batasan fitur.

## Menjalankan di macOS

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
