# Desain

Dua acuan dengan peran berbeda:

- **[Winc](https://winc.si)** untuk rupa: susunan, kerapatan, warna, dan kontrol.
- **RaKit** untuk perilaku: alur, shortcut, dan urutan informasi tetap seperti di [inventaris fitur](features.md).

Bila bertentangan, perilaku RaKit yang dipertahankan.

Winc berlisensi GPL-3.0. Yang diambil hanya kesan dan pola interaksi yang terlihat dari [situs](https://winc.si), [manualnya](https://winc.si/manual/), dan tampilan aplikasinya. Kode, ikon, nama tema, dan nilai warnanya tidak disalin.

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

# Sistem desain

Target: tenang, datar, dan rapi. Hierarki dibentuk oleh jarak, isian lembut, dan bobot teks, bukan oleh garis. Angka di bawah dalam pt, nilai buatan sendiri yang disetel di aplikasi nyata. Kontrol diwujudkan sekali di `crates/rakit-app/src/ui.rs`.

## Prinsip

1. **Satu bingkai, beberapa kartu.** Latar jendela netral; isi berada di kartu. Kartu dipisah celah, bukan garis.
2. **Tanpa border secara default.** Kontrol dikenali dari isian lembut. Border hanya untuk tab segmented yang aktif, popup, dan cincin fokus.
3. **Satu aksen.** Aksen hanya untuk aksi utama, toggle nyala, seleksi teks, dan fokus. Baris terpilih memakai isian netral.
4. **Ikon diam.** Aksi sekunder berupa ikon tanpa latar sampai hover. Aksi milik satu baris atau blok muncul saat hover.
5. **Tiga tingkat teks.** Utama, sekunder, redup. Tidak ada tingkat keempat.

## Token

| Jarak | Nilai |
| --- | --- |
| Skala | 4, 8, 12, 16, 24. Tidak ada angka di luar skala |
| Celah antar-kartu dan tepi jendela | 6 |
| Padding isi kartu, baris setelan | 12, 16 |
| Jarak antar-kelompok | 24 |

| Radius | Dipakai oleh |
| --- | --- |
| 6 | button, input, baris daftar, tab, item menu |
| 10 | kartu, kelompok setelan, popup, dialog |
| penuh | toggle, titik status |

| Tinggi | Dipakai oleh |
| --- | --- |
| 24 | kontrol ringkas: ikon di header, tab, baris tree |
| 28 | button, input, search, baris sidebar |
| 40 | title bar dan tab bar |
| 26 | status bar |

Ikon: 14 di kontrol ringkas, 16 di lainnya. Satu set (Codicons) dengan warna teks sekunder.

| Teks | Ukuran, bobot | Dipakai oleh |
| --- | --- | --- |
| Judul | 18 medium | judul halaman detail, dialog |
| Isi | 13 reguler | UI umum |
| Kecil | 12 reguler | deskripsi, metadata, status bar |
| Label kelompok | 12 reguler, warna redup | judul di atas kelompok; tanpa huruf kapital semua |

## Warna

Komponen hanya memakai peran `Theme`, sehingga semua tema RaKit tetap berlaku ([D26](decisions.md)). Tidak ada nilai warna di layar.

| Permukaan | Peran |
| --- | --- |
| Bingkai jendela, title bar, status bar | `frame` |
| Kartu isi | `surface` |
| Kelompok setelan, sidebar di dalam dialog | `panel` |
| Isian button, input, track segmented | `control` |
| Hover dan baris terpilih | `raised` |
| Garis pemisah di dalam kartu | `line` |
| Teks utama, sekunder, redup | `text`, `secondary`, `muted` |
| Aksi utama, teks di atasnya | `accent`, `accent_contrast` |

## Komponen

| Komponen | Bentuk | Keadaan |
| --- | --- | --- |
| Button | Tinggi 28, isian `control`, tanpa border | hover `raised`; nonaktif redup |
| Button utama | Isian `accent`. Maksimal satu per layar atau dialog | hover sedikit pudar |
| Button ikon | Persegi 24 atau 28, tanpa latar, selalu ber-tooltip | hover `raised`; aktif `raised` |
| Input dan search | Tinggi 28, isian `control`, ikon di kiri, tombol opsi di dalam kotak, tanpa border | fokus: isian jadi warna kartu dengan satu garis `accent` 1 pt, tanpa halo |
| Select | Teks nilai + panah dua arah, tanpa kotak | hover `raised` |
| Toggle | 32 × 18, nyala `accent` | pengganti checkbox di Settings |
| Segmented | Track `control`; pilihan aktif pil `surface` berborder `line` | untuk tab di dalam panel |
| Tab dokumen | Teks + ikon; aktif berisi `surface`, tidak aktif berisi tipis agar batasnya terlihat; tombol tutup saat hover | tanpa garis bawah |
| Baris daftar | Tinggi 24 (tree) atau 28 (sidebar), radius 6, menjorok 8 dari tepi | hover dan terpilih `raised` |
| Baris setelan | Judul 13, deskripsi 12 redup di bawahnya, kontrol di kanan | pemisah 1 pt menjorok 16 |
| Kelompok setelan | Label redup di atas, kartu `panel` radius 10 | |
| Menu dan popup | `surface`, border `line`, radius 10, bayangan lembut, menempel pada pemicunya | item hover `raised` |
| Dialog | Lebar 420, padding 16; aksi di kanan bawah, Batal lalu aksi utama | Escape dan klik area redup menjalankan aksi Batal |
| Resize handle | Berada di celah; tidak terlihat saat diam | hover, drag, fokus: garis `accent` 2 pt |
| Status bar | Teks 12 sekunder: path di kiri, status dan toggle di kanan | item hover `raised` |
| Keadaan kosong | Ikon, satu kalimat, maksimal tiga aksi dengan shortcut | |

## Susunan layar

**Jendela utama.** Bingkai `frame` berisi kartu sidebar (bila dibuka) dan kartu isi, celah 6. Traffic light dan ikon mode sidebar berada di kartu sidebar; tab berada di baris atas kartu isi. Status bar di bawah, di atas bingkai.

**Terminal.** Setiap pane satu kartu tanpa garis antar-pane. Header pane hanya ada saat split, berupa teks redup tanpa latar; pegangan pindah dan tombol muncul saat hover. Pane aktif ditandai cincin `accent` tipis. Composer menyatu dengan kartu, dipisah satu garis `line`.

**Settings.** Sidebar `panel` selebar 200 berisi search dan daftar kategori. Kanan: breadcrumb, lalu kelompok setelan.

**Daftar dan detail** (SSH, Database, Network, Git). Segmented di atas, daftar di kiri, detail di kanan, satu garis pemisah.

## Aturan

- Jangan menulis angka radius, tinggi, atau warna di layar. Pakai token dan komponen dari `ui.rs`.
- Jangan membungkus kartu di dalam kartu, dan jangan memberi border sekaligus isian.
- Isi Terminal tidak memakai bayangan, blur, atau animasi agar jalur gambarnya tetap murah.
- Warna tidak pernah menjadi satu-satunya penanda status.
- Setiap ikon punya tooltip dan nama aksesibel. Semua aksi bisa dicapai dari keyboard, termasuk yang baru muncul saat hover.
- Light dan dark dirancang bersama, dan diperiksa bersama.

## Urutan penerapan

Setiap tahap diperiksa di aplikasi sebelum lanjut.

1. Token dan komponen dasar di `ui.rs`.
2. Bingkai jendela, kartu, tab, status bar.
3. Pane Terminal dan composer.
4. Settings.
5. Explorer, Git, SSH/SFTP, Database, Notes, Network, System Monitor.
6. Menu, dialog, keadaan kosong.

Status: tahap 1 dan 2 diterapkan. Split pane sudah berupa kartu dan Settings sudah memakai kelompok, toggle, dan segmented; keduanya belum diperiksa di aplikasi. Traffic light masih di title bar. Di Settings, select, input angka, popup, dan breadcrumb masih gaya lama.

Network Tools memakai segmented yang sama dengan pengalih tab di Settings, kolom hasil tanpa garis antarbaris, serta field dan tombol dari komponen bersama. Daftar saran host memakai sorotan netral yang sama dengan Explorer.

## Ide dari Winc setelah paritas

Bukan bagian dari paritas dan tidak dikerjakan sebelum gerbang benchmark: titik status program di tab lewat OSC 7501 dan OSC 9;4, konfirmasi saat menempel beberapa baris tanpa bracketed paste, dan port forward otomatis saat membuka tautan `localhost` di sesi SSH. Periksa dulu mana yang sudah dimiliki RaKit.
