# Desain

Dua acuan dengan peran berbeda:

- **[Winc](https://winc.si)** untuk rupa: susunan, kerapatan, warna, dan kontrol.
- **RaKit** untuk perilaku: alur, shortcut, dan urutan informasi tetap seperti di [inventaris fitur](features.md).

Bila bertentangan, perilaku RaKit yang dipertahankan.

Winc berlisensi GPL-3.0. Yang diambil hanya kesan dan pola interaksi yang terlihat dari [situs](https://winc.si) dan [manualnya](https://winc.si/manual/). Kode, ikon, nama tema, dan nilai warnanya tidak disalin.

## Yang diambil dari Winc

| Pola | Penerapan di RaKit |
| --- | --- |
| Panel berupa kartu bersudut bulat di atas bingkai netral, dipisah celah tipis, bukan garis | Explorer, setiap pane Terminal, dan preview masing-masing satu kartu |
| Title bar menyatu dengan isi | Traffic light berada di kartu kiri, tab di baris yang sama |
| Tab ringan: teks saja, tab aktif berupa pil dengan warna aksen pudar | Tab Terminal, termasuk mode tab vertikal |
| Satu warna aksen, dipakai hanya untuk pilihan, fokus, dan aksi | Semua kontrol |
| Baris rapat, tinggi seragam, metadata berwarna redup | Explorer, Git, history, host SSH |
| Status bar tipis: path yang bisa diklik di kiri, status dan toggle di kanan | cwd dan branch pane aktif; pengalih SSH, Notes, Network |
| Command palette di atas tengah, shortcut rata kanan | Command Palette dan Recent |
| Keadaan kosong berisi beberapa aksi dan shortcut-nya | Tab baru, Notes, Database |
| Settings dengan pencarian, daftar kategori, kartu per kelompok, dan contoh tema bergambar | Settings dan pemilih tema |
| Diff berdampingan dengan penghubung antar-hunk | Git Changes, Fase 2 |

## Yang tetap milik RaKit

- Terminal adalah layar utama. Tidak ada editor di tengah, dan Terminal bukan panel bawah.
- Composer, command block, dan sticky header tetap ada. Winc tidak punya padanannya.
- Explorer tertutup secara default dan hanya muncul saat diminta. Sidebar aplikasi yang dulu dihapus tidak kembali.
- Status bar tidak menampilkan metrik CPU/RAM; footer metrik sudah dihapus dari RaKit.
- Quake, 100 tema, dan Terminal Background tetap didukung. Kartu harus terbaca di atas foto dan blur.

## Token awal

Nilai awal buatan sendiri, disetel di aplikasi nyata pada Fase 1.

| Token | Nilai |
| --- | --- |
| Celah antar-kartu dan tepi jendela | 6 pt |
| Radius kartu, kontrol | 10 pt, 6 pt |
| Tinggi title/tab bar, baris daftar, status bar | 40 pt, 26 pt, 26 pt |
| Teks UI, metadata, Terminal | 13 pt, 12 pt, 13 pt |
| Durasi transisi | Slide 140–200 ms tanpa fade ([D16](decisions.md#d16-gerak-hanya-berupa-slide)); nol bila Reduce Motion aktif |

Warna memakai nama peran, bukan nilai: `frame`, `surface`, `raised`, `text`, `text-muted`, `accent`, `accent-soft`, `success`, `warning`, `danger`. Semua tema RaKit dipetakan ke peran ini, sehingga komponen tidak pernah memilih warna sendiri.

## Aturan

- Sudut bulat hanya di kartu. Isi Terminal tidak memakai bayangan, blur, atau animasi agar jalur gambarnya tetap murah.
- Fokus pane terlihat dari garis aksen pada kartu, bukan hanya dari kursor.
- Warna tidak pernah menjadi satu-satunya penanda status.
- Kontrol diambil dari `crates/rakit-app/src/ui.rs`; layar tidak membuat gaya button sendiri. Area lama dipindahkan bertahap, Settings lebih dulu.
- Semua pembatas resize memakai `resize_handle` dari modul yang sama: garis 1 pt, garis aksen 2 pt saat hover, drag, atau fokus, tanpa grip.
- Setiap ikon punya tooltip dan nama aksesibel. Semua aksi bisa dicapai dari keyboard.
- Light dan dark dirancang bersama, dan diperiksa bersama.

## Ide dari Winc setelah paritas

Bukan bagian dari paritas dan tidak dikerjakan sebelum gerbang benchmark: titik status program di tab lewat OSC 7501 dan OSC 9;4, konfirmasi saat menempel beberapa baris tanpa bracketed paste, dan port forward otomatis saat membuka tautan `localhost` di sesi SSH. Periksa dulu mana yang sudah dimiliki RaKit.
