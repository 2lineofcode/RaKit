# Keputusan

Tambahkan keputusan baru di bawah. Keputusan yang berubah ditandai "diganti oleh", bukan dihapus.

## D1. GPUI, bukan CPUI

**24 Desember 2026. Berlaku, menunggu bukti Fase 0.**

Memakai GPUI 0.3 dari Zed dan [GPUI Kit](https://github.com/longbridge/gpui-kit) 1.1.

- Selisih memori kecil terhadap masalahnya. Pada spike, GPUI memakai 38 MB lebih banyak saat diam dan 18 MB saat aktif. RaKit memakai 466 MB.
- GPUI memakai CPU lebih sedikit saat empat split mencetak output, yaitu 27% dibanding 41% satu core. Scroll dan ketik setara.
- Notes dan Database butuh editor kode, tabel virtual, dan Markdown. GPUI Kit sudah punya; di CPUI harus dibuat sendiri.
- Quake dan background blur butuh panel non-activating dan blur jendela. GPUI punya, CPUI belum.
- CPUI baru berumur sekitar empat minggu dan sebagian besar dikerjakan satu orang.
- Tampilan seperti [Winc](design.md) tidak bergantung pada CPUI. Editor, Markdown, dan diff Winc berada di kode GPL-nya sendiri, jadi tidak ikut didapat dengan memilih CPUI.

Yang dikorbankan: footprint dasar dan binary lebih besar, Rust 1.100, dan API yang masih sering berubah sebelum 1.0.

**Dibuka lagi bila** salah satu ini terjadi: IME gagal di Terminal dan tidak bisa ditambal; latensi input melewati ambang [benchmark](benchmark.md) karena GPUI; atau footprint di luar grid melebihi 150 MB pada S1. CPUI menjadi pembanding pertama.

## D2. Satu framework, tanpa lapisan abstraksi UI

CPUI 0.4.3 dan GPUI 0.3.0 tidak bisa berada di satu `Cargo.lock`, dan lapisan abstraksi untuk keduanya hanya menambah kode. Yang dijaga adalah batasnya: crate selain `rakit-app` tidak boleh bergantung pada GPUI. Bila framework diganti, yang ditulis ulang hanya UI.

## D3. Grid tetap `alacritty_terminal`, scrollback harus dipadatkan

RaKit sudah memakai `alacritty_terminal` 0.26 beserta tesnya, jadi perilaku terminal ikut terbawa. Masalahnya memori: setiap sel 24 byte dan setiap baris disimpan selebar kolom, walaupun isinya kosong. Sembilan grid 120 kolom dengan 20.000 baris, yaitu default RaKit, memakan **572 MB** sebelum UI digambar.

Tanpa perubahan di sini, target footprint S1 tidak mungkin tercapai dengan framework apa pun. Urutan yang diuji di Fase 0:

1. Grid alacritty menyimpan riwayat pendek, baris lama pindah ke penyimpanan padat (teks UTF-8 + rentang gaya).
2. `libghostty-vt`, bila opsi pertama merusak reflow, seleksi, atau pencarian.

Mengecilkan default scrollback bukan solusi, karena itu mengurangi fitur.

## D4. Renderer Terminal memakai primitif GPUI

Baris digambar lewat `canvas` dan `shape_line`. Renderer Metal lama tidak dibawa. Renderer Metal sendiri hanya dipertimbangkan bila profil gerbang benchmark menunjukkan jalur GPUI sebagai penyebab kegagalan.

## D5. Data dev terpisah dari build apa pun

**Diganti oleh D11.**

Root, bundle ID, dan Keychain sendiri, dengan penjaga yang menolak folder RaKit. Rinciannya di [data](data.md).

## D6. Terminal inti, lalu gerbang benchmark

**Diganti oleh D13.**

Fase 2 dan seterusnya tidak dimulai sebelum [benchmark](benchmark.md) lulus. Fase 1 dibatasi pada hal yang diperlukan agar perbandingannya adil.

## D7. Bahasa UI

Teks milik aplikasi berbahasa Inggris secara default dengan terjemahan Indonesia, sama seperti RaKit. Pustaka terjemahan dipilih saat Settings dikerjakan.

## D8. Rupa mengikuti Winc, perilaku mengikuti RaKit

**24 Desember 2026, atas permintaan pemilik proyek.** Winc menjadi acuan UI/UX. Batas penerapannya, termasuk lisensi GPL dan hal yang tetap milik RaKit, ada di [desain](design.md).

## D9. Status bar Terminal dan ambang benchmark disetujui

**24 Desember 2026, disetujui pemilik proyek.**

Status bar tipis mengikuti [desain](design.md). Isinya path, branch, dan pengalih fitur saat tersedia. Ambang di [benchmark](benchmark.md#syarat-lulus) dikunci sebelum pengukuran resmi.

## D10. Satu worker PTY untuk prototipe satu pane

Worker Fase 0 membaca PTY nonblocking dan langsung memproses satu potongan ke grid. Tekanan balik memakai buffer PTY milik sistem. Antrean input berbatas dan sinyal perubahan ke UI menyimpan paling banyak satu notifikasi. Evaluasi kebutuhan pemisahan pembaca dan parser dari hasil profil beban panjang.


## D11. Profil normal memakai direktori data RaKit

**24 Desember 2026, atas arahan pemilik proyek.** Lokasi standar adalah `~/Documents/RaKit` agar data RaKit bisa dipakai kembali. Tes dan benchmark memakai profil terisolasi. Setiap fitur membuktikan kompatibilitas baca dan tulis sebelum mengaktifkan penulisan ke profil normal. Bundle ID dan Keychain RaKit Native tetap memakai namespace sendiri.


## D12. Baris dingin Alacritty disimpan padat di dalam grid

Prototipe mengikuti D3 dengan menyimpan 64 baris riwayat terbaru sebagai sel biasa. Baris yang lebih lama menyimpan karakter UTF-8, indeks gaya, dan atribut tambahan. Pembacaan mengembangkan baris sesuai kebutuhan. Penyimpanan terintegrasi dengan ring buffer Alacritty agar clear scrollback, alternate screen, reflow, seleksi, dan pencarian tetap lewat implementasi yang sama. Baris dengan kombinasi gaya yang lebih besar dalam format padat akan tetap memakai sel biasa.


## D13. Porting fitur didahulukan

**24 Desember 2026, atas arahan pemilik proyek.** Lanjutkan porting mengikuti urutan inventaris. Tes fitur, uji IME manual, dan pengukuran resmi dijalankan setelah porting. Hasil benchmark tetap menjadi syarat rilis. Ambang D9 tetap berlaku.

## D14. Susunan UI mengikuti RaKit lama

Dibandingkan berdampingan, UI native yang hanya berfungsi terasa jauh di bawah RaKit lama. Untuk Terminal, susunan RaKit lama menjadi acuan lebih dulu: title bar berisi tab, composer dengan chip folder dan Git, command block dengan aksi saat disorot, dan Explorer berbentuk tree. Kartu bergaya Winc di [desain](design.md) ditunda sampai paritas rupa dengan RaKit tercapai.

Ukuran, warna, dan jarak diambil dari CSS RaKit lama. Ikonnya sama dengan RaKit lama: Codicons (CC BY 4.0) dan Simple Icons (CC0); atribusinya ada di `crates/rakit-app/assets/icons/LICENSE-CODICONS`.

## D15. Kode Warp boleh diadaptasi

**24 Desember 2026, atas permintaan pemilik proyek.** RaKit Native dipakai sendiri, jadi kode Warp boleh dibaca dan diadaptasi agar perilaku terminalnya matang. RaKit lama tetap menentukan fitur apa yang ada.

`warpui` dan `warpui_core` berlisensi MIT, sisanya AGPL v3. Kewajiban AGPL berlaku saat aplikasi dibagikan: sebelum itu, proyek harus dilepas sebagai AGPL v3 beserta source-nya, atau bagian hasil adaptasi ditulis ulang. Karena itu tiap berkas hasil adaptasi diberi penanda asal dan lisensi.

## D16. Gerak hanya berupa slide

**24 Desember 2026, atas permintaan pemilik proyek.** Modal, menu, drawer, panel, dan bar muncul dengan geser 140–200 ms, tanpa fade. Latar gelap modal tampil langsung. Isi grid Terminal tetap tanpa animasi, dan Reduce Motion mematikan semua gerak. Kodenya ada di `crates/rakit-app/src/motion.rs`.

## D17. Binary dicap SDK macOS 15

**24 Desember 2026, atas permintaan pemilik proyek.** Tombol window harus seukuran RaKit lama (12pt, jarak 20pt). macOS 26 memilih ukuran itu dari versi SDK di binary, jadi `crates/rakit-app/build.rs` mencapnya 15.0. Akibatnya kontrol AppKit lain, termasuk dialog konfirmasi native, juga memakai rupa sebelum macOS 26.

## D18. Lampiran gambar agent mengikuti Warp

**26 Desember 2026, atas permintaan pemilik proyek.** Ini menyimpang dari RaKit lama, yang mengirim path atau file URL ke semua agent. Sekarang di sesi lokal, setiap gambar dimasukkan ke clipboard sistem, lalu RaKit mengirim Ctrl+V (`0x16`) ke PTY. Agent membaca gambar dari clipboard seperti saat pengguna menekan paste sendiri. Jeda 300 ms dipasang antar gambar. Cara ini diambil dari Warp (`use_agent_footer` di `app/src/terminal/view/use_agent_footer/mod.rs`); kodenya tidak disalin dan logikanya ditulis ulang.

Dampaknya: clipboard pengguna ikut berganti. Tombol lampiran juga muncul untuk semua agent yang terdeteksi.

Sesi SSH tetap memakai jalur upload dan path. Clipboard Mac tidak bisa dibaca agent di server. Agent yang dikenali lewat SSH memakai file URL untuk Codex dan OpenCode, dan path biasa untuk agent lain.

Deteksi agent memakai command yang dilacak dari composer. Kalau command tidak dilacak, RaKit membaca proses foreground PTY lewat `tcgetpgrp` dan `ps -o args=`, sekali per detik selama command berjalan. Argumen proses hanya dipakai untuk mengenali nama agent dan tidak disimpan.

## D19. Quake mengikuti pilihan animasi RaKit

Quake menerapkan Off, Slide, Fade, dan Genie untuk transisi buka dan tutup. Genie memakai penyusutan persegi panjang seperti RaKit lama. Reduce Motion mematikan semua transisi. D16 tetap berlaku untuk gerak panel dan menu biasa.

## D20. Perender Markdown Terminal berjalan di Rust

**Mermaid dan rumus diganti oleh D33.**

Preview Terminal memakai RaTeX dengan font KaTeX untuk rumus dan mermaid-rs-renderer untuk diagram. Keduanya berjalan di worker dan menghasilkan gambar di memori. Perender diagram membatasi ukuran keluaran dan menolak referensi gambar eksternal. Cakupan rumus dan diagram mengikuti pustaka native dan perlu dibandingkan dengan RaKit lama. Editor Notes dibahas pada fasenya.

## D21. CLI agent mengikuti Warp

**25 Desember 2026, atas permintaan pemilik proyek.** Perlakuan untuk CLI agent (Codex, Claude Code, dan lainnya) mengikuti Warp. Ini menambah fitur di luar RaKit lama. Agent Mode cloud milik Warp tidak termasuk.

- Tidak ada input prompt tambahan. Pengguna mengetik di input bawaan agent; input terpisah gaya Warp sempat dicoba dan ditolak pemilik proyek.
- Saat agent berjalan, tombol edit Mac diterjemahkan untuk input bawaan agent: Cmd+←/→ ke awal/akhir baris, Cmd+Backspace hapus baris, Option+←/→ per kata, Option+Backspace hapus kata, Shift+Enter baris baru. Klik di baris kursor memindahkan kursor. Seleksi di baris itu bisa dihapus, dipotong (Cmd+X), atau diganti dengan mengetik dan paste. Kodenya di `pane/agent_keys.rs`.
- Terminal Background disembunyikan selama CLI agent berjalan dan untuk program layar penuh.
- Drag di output agent membuat seleksi RaKit (Cmd+C), sedangkan klik biasa tetap diteruskan ke agent. Permintaan salin dari program (OSC 52) ditulis ke clipboard; program tidak bisa membacanya.
- Bar agent menampilkan logo agent (nama di tooltip, seperti RaKit lama) dan tombol berlabel.
- Bar agent memuat tombol lampiran, Explorer, dan Git Changes.
- Deteksi memakai command dari composer, lalu proses foreground PTY, sehingga alias ikut dikenali di sesi lokal.

## D22. Status CLI agent dan kirim konteks ke agent

**25 Desember 2026, atas permintaan pemilik proyek.** Lanjutan D21.

- Status agent (Claude Code dan Codex) dibaca dari hook milik agent, bukan dari menebak isi terminal. Hook dipasang atau dihapus hanya lewat tombol di Settings, digabung dengan konfigurasi pengguna dan dibackup. Hook diam di luar pane RaKit dan hanya mengirim jenis kejadian. Bila tidak ada kabar 2 detik setelah Ctrl+C, giliran dianggap dibatalkan. Sesi SSH belum didukung.
- Seleksi kode dari preview, hunk, file, dan komentar review dari Git Changes bisa ditempel ke input agent dengan format prompt seperti Warp. Teks tidak pernah dikirim otomatis.
- Settings → Terminal → Input memuat pilihan bar agent (`terminal.agentBar`) dan daftar command tambahan yang dianggap agent (`terminal.agentCommands`). Kedua key ini baru dan tidak ada di RaKit lama.

## D23. API key AI disimpan di file

**25 Desember 2026, atas permintaan pemilik proyek.** Mengubah bagian Keychain pada D5 untuk API key AI saja.

- Build dev ditandatangani ad-hoc, sehingga Keychain meminta password lagi setelah setiap rebuild.
- API key disimpan sebagai teks biasa di `~/Library/Application Support/RaKit Native/ai-keys.json` (folder `0700`, file `0600`), dibedakan menurut profil dan URL server. Lokasinya di luar `~/Documents` agar tidak ikut tersinkron.
- Risiko yang diterima: program lain yang berjalan sebagai user yang sama bisa membacanya, dan file bisa ikut backup.
- Key lama di Keychain tidak dibaca; isi ulang sekali di Settings → AI. Password SSH dan database tetap di Keychain.

## D24. Profil normal dibuka untuk ditulis

**25 Desember 2026, atas permintaan pemilik proyek.** RaKit Native memakai dan menulis `~/Documents/RaKit`.

- Diperiksa: skema SQLite (`001-initial-schema.sql`), bentuk layout Terminal, ID shortcut, daftar font dan motif sama dengan RaKit lama. Diperiksa dari kode dan tes fixture, belum dengan menjalankan kedua aplikasi bergantian.
- `terminal.agentBar` dan `terminal.agentCommands` pindah ke `native-settings.json`.
- Sebelum tulisan pertama, settings, shortcut, gambar latar, dan database disalin ke `backups/before-native/`. Bila gagal, profil tetap hanya-baca.
- Password SSH milik RaKit lama tetap hanya bisa dipakai di RaKit lama. Password yang disimpan RaKit Native juga tidak bisa dipakai di RaKit lama.
- Jangan menjalankan kedua aplikasi bersamaan: layout tab yang ditutup terakhir menimpa yang lain.

## D25. Editor Notes ditulis sendiri di GPUI

**25 Desember 2026.** Editor bawaan GPUI Kit tidak bisa menyembunyikan penanda Markdown per baris atau memakai ukuran teks berbeda, sehingga Live Preview RaKit tidak bisa dibuat di atasnya.

- `rakit-app/src/notes/editor.rs` menggambar satu elemen teks per baris dan menangani IME, seleksi, undo, serta kursor sendiri. Mode Source memakai editor yang sama.
- Blok kode, math, tabel, dan paragraf bertautan dirender dengan perender Markdown yang sudah ada.
- Penyimpanan (`rakit-core/src/notes`) disalin dari `src-tauri/src/notes` pada `3cab6227` beserta tesnya.
- Semua baris digambar tanpa virtualisasi; batas 64 KiB per catatan menjadi batas atasnya. Ukur pada benchmark, tambahkan virtualisasi bila perlu.

## D26. Warna tema komunitas mengikuti RaKit lama

**25 Desember 2026, atas permintaan pemilik proyek.** Warna tema komunitas di seluruh aplikasi, bukan hanya popup menu bar, diturunkan dengan rumus `preset` di `themes.ts` RaKit lama, termasuk penyesuaian kontras teks dan aksen. Untuk warna, ini menggantikan acuan Winc di [desain](design.md); susunan dan kontrol tidak berubah. Peran `card` ditambahkan untuk blok yang di RaKit lama memakai `--card`.

## D27. Quake mengubah jendela utama menjadi panel selama tampil

Seperti RaKit lama, Quake harus berupa NSPanel non-activating agar tetap di atas Space lain dan app fullscreen. GPUI tidak bisa memindahkan workspace antar jendela, jadi class jendela utama ditukar ke `GPUIPanel` saat tampil dan dikembalikan saat ditutup. Ini bergantung pada internal GPUI (ivar dan method kedua class identik) serta selector privat `_setPreventsActivation:`. Periksa ulang setiap upgrade GPUI.

## D28. Kata sandi PostgreSQL hanya disimpan di memori

**26 Desember 2026, atas keputusan pemilik proyek.** RaKit Native meminta kata sandi saat membuka koneksi PostgreSQL. Kata sandi yang diterima server dapat dipakai selama koneksi terbuka. Menutup koneksi, mengganti target, atau keluar dari aplikasi mengakhiri masa pakainya.

Keputusan ini menggantikan ketentuan Keychain untuk PostgreSQL di D23. Referensi kredensial pada profil lama dipertahankan agar RaKit lama tetap dapat memakai profil tersebut.

## D29. Rupa Winc diterapkan sekarang lewat sistem desain

**26 Desember 2026, atas permintaan pemilik proyek.** Penundaan kartu bergaya Winc di D14 berakhir: UI dirapikan mengikuti [sistem desain](design.md) tanpa menunggu paritas rupa dengan RaKit. Perilaku tetap mengikuti RaKit, dan warna tetap dari tema RaKit (D26).

## D30. Database Workspace hanya membuka satu koneksi

**26 Desember 2026, atas permintaan pemilik proyek.** Membuka koneksi lain menutup koneksi yang sedang terbuka. Tab tabel dari koneksi lama ikut tertutup, sedangkan tab query tetap ada dalam keadaan terlepas. Selama koneksi lama masih menjalankan sesuatu, pergantian ditolak.

## D31. Profil server dengan password lama boleh diedit

**26 Desember 2026, dipilih pemilik proyek.** Profil yang menyimpan referensi Keychain dari RaKit lama sekarang bisa diedit. Kalau target koneksi (host, port, database, user, atau opsi lain) berubah, referensi password dilepas dan password diisi ulang saat menyambung. Kalau hanya nama yang berubah, referensi tetap disimpan. RaKit Native tidak pernah membaca atau menghapus item Keychain lama, jadi item itu tertinggal. Profil seperti ini juga boleh dihapus, dengan item Keychain yang sama tertinggal.

## D32. Kata sandi PostgreSQL bisa diingat di file lokal

**26 Desember 2026, dipilih pemilik proyek.** Mengubah D28: kata sandi tidak lagi hanya di memori.

- Centang **Ingat password** (bawaan aktif) ada di dialog sambung dan di wizard.
- Disimpan sebagai teks biasa di `~/Library/Application Support/RaKit Native/database-passwords.json` (file `0600`), terikat pada profil dan target koneksinya. Target yang berubah tidak memakai kata sandi lama.
- Kata sandi yang ditolak server dan profil yang dihapus membuang entrinya.
- Risiko yang diterima sama dengan D23: program lain yang berjalan sebagai user yang sama bisa membacanya, dan file bisa ikut backup.
- Keychain tidak dipakai karena build dev ditandatangani ad-hoc.


## D33. Aplikasi dibuat ringan: database hanya SQLite dan PostgreSQL

**26 Desember 2026, dipilih pemilik proyek.** RaKit Native pada dasarnya aplikasi terminal, jadi yang jarang dipakai dibuang.

- Database hanya SQLite dan PostgreSQL. MySQL, MariaDB, TiDB, CockroachDB, YugabyteDB, TimescaleDB, Redshift, ClickHouse, Redis, Valkey, Elasticsearch, OpenSearch, dan MongoDB dihapus. Menggantikan bagian paritas untuk konektor itu.
- Profil konektor yang dihapus tetap tersimpan di vault, tampil dengan ikon server, dan tidak dibuka.
- Pratinjau Markdown tidak lagi menggambar Mermaid dan rumus LaTeX; keduanya tampil sebagai teks.
- Grammar sorotan Swift, C++, dan Ruby dihapus. File itu tampil tanpa warna.

## D34. Kata sandi SSH disimpan di file lokal

**27 Desember 2026, atas permintaan pemilik proyek.** Penyimpanan password SSH di Keychain pada D23 diganti file lokal. Terminal SSH, SFTP, dan Port Forwarding memakai penyimpanan yang sama.

- Setiap password yang disimpan memakai satu file di `~/Library/Application Support/RaKit Native/ssh-passwords/` dengan izin file `0600` dan direktori `0700`. Profil terisolasi memakai subdirektori `ssh-passwords` di root profilnya.
- File berisi teks biasa. Password terikat ke profil dan alamat, pengguna, serta port SSH. Mengganti atau menghapus password membersihkan file lama setelah perubahan profil berhasil.
- Referensi lama tetap bisa dibaca dari vault. Isi ulang password sekali lewat Edit host untuk mengganti referensi Keychain Native dengan referensi file. Item Keychain yang lama tidak dibaca atau dihapus oleh RaKit Native.

## D35. File kredensial berada di direktori profil

Atas permintaan pemilik proyek, lokasi file pada D23, D32, dan D34 dipindahkan ke root profil. Profil normal memakai `~/Documents/RaKit/` untuk `ai-keys.json`, `database-passwords.json`, dan `ssh-passwords/`. Profil terisolasi memakai root masing-masing.

Saat profil normal dibuka, RaKit memindahkan kredensial file dari Application Support sebelum jendela ditampilkan. Entri JSON milik profil lain tetap di lokasi lama. File lama dibersihkan setelah salinannya berhasil disimpan. Keychain tetap tidak diakses.

File tetap berupa teks biasa dengan izin `0600`. Pemilik proyek menerima bahwa file bisa ikut sinkronisasi Documents dan backup.

## D36. RaKit berdiri sendiri

**27 Desember 2026, atas permintaan pemilik proyek.** Aplikasi ini bernama RaKit dan tidak lagi mengacu ke versi Tauri lama.

- Perilaku yang diharapkan ditentukan oleh repo ini ([fitur](features.md), [desain](design.md), dan keputusan). Repo lama bukan lagi acuan. Ini menggantikan "perilaku mengikuti RaKit" di D8, D14, D15, D21, dan D29 sebagai syarat.
- Paritas bukan lagi syarat rilis, dan ambang benchmark yang relatif terhadap aplikasi lama (D9) dicabut.
- Data yang sudah ada di `~/Documents/RaKit` harus tetap terbaca.
- Bundle ID tetap `dev.rakit.native.dev`. Lokasi lama `Application Support/RaKit Native` tetap dikenali sebagai sumber migrasi kredensial pada D35.
- Keputusan lama yang menyebut "RaKit Native" atau "RaKit lama" dibiarkan sebagai sejarah.

## D37. Dialog Git memakai fade dan slide

**28 Desember 2026, atas permintaan pemilik proyek.** Di dialog Git, D16 tidak lagi membatasi gerak ke slide saja. Dialog dan latarnya muncul dengan fade dan geser (260 ms) serta hilang dalam 150 ms. Isi tab, menu, dialog aksi, baris daftar (bergantian), dan diff yang baru dibuka ikut fade. Indikator tab meluncur, dan panah perubahan menggulir halus. Reduce Motion tetap mematikan semuanya. Dialog dan panel lain masih mengikuti D16.

## D38. Settings dirapikan menurut fungsinya

**28 Desember 2026, atas permintaan pemilik proyek.**

- Terminal mendapat tab Agents: agent bar, perintah agent tambahan, notifikasi agent, relay SSH, dan hook status. Ini memindahkan agent bar dan perintah tambahan dari Terminal → Input (D22). Tab Notifications hanya berisi notifikasi command panjang.
- Input type pindah ke Terminal → Input. Close to menu bar dan Hide from Dock pindah ke General → Menu Bar. Pengaturan font Notes pindah ke General → Appearance.
- Field Name pada AI dihapus dari UI. Key `/ai/name` tetap dibaca dan ditulis preset, jadi format data tidak berubah.
- Key baru `/nativeAi/commit` (default aktif) mengatur draf pesan commit AI di Git.
- Kontrol yang sedang tidak berpengaruh tampil nonaktif. Dock tidak disembunyikan bila menu bar tidak punya item.

## D39. Composer menjadi kartu mengambang

**28 Desember 2026, atas permintaan pemilik proyek.** Composer tidak lagi menyatu dengan kartu pane dengan satu garis pemisah. Ia tampil sebagai kartu sendiri, dan mendapat border serta glow warna aksen saat fokus. Tidak ada animasi terus-menerus.

## D40. Layar awal terminal dan penanda command selesai

**28 Desember 2026, atas permintaan pemilik proyek.**

- Terminal kosong menampilkan sapaan, folder terakhir, host SSH, command tersimpan, dan shortcut. Pengaturan lama (`show terminal shortcuts`) mengatur seluruh layar ini. Kartu hanya muncul di shell lokal. Command tersimpan hanya diisikan ke composer, tidak dijalankan.
- Di layar ini motif background muncul dengan fade sekali. Command yang berjalan 5 detik atau lebih meninggalkan garis hijau atau merah yang memudar di atas composer. Ini pengecualian dari D16. Tidak ada animasi terus-menerus, dan Reduce Motion mematikan keduanya.
- Block yang sukses mendapat garis tepi hijau, seperti block gagal yang sudah bergaris merah.

## D41. Hanya kegagalan yang ditandai

**28 Desember 2026, atas permintaan pemilik proyek.**

- Menggantikan bagian D40 tentang warna hijau: block sukses tidak punya garis tepi, dan command lama yang sukses tidak memunculkan kilatan.
- Block gagal tetap bergaris merah, dan command yang gagal setelah 5 detik atau lebih tetap memunculkan kilatan merah.

## D42. Gerak di popup menu bar

**28 Desember 2026, atas permintaan pemilik proyek.** Saat dibuka dan ditutup, seluruh window popup (termasuk bayangannya) fade sambil turun atau naik 10 pt lewat animasi AppKit (220 ms masuk, 160 ms keluar). Popup dibuka dengan data terakhir supaya tidak terisi bertahap. Angka CPU, GPU, dan RAM, grafik batang, serta meter RAM bergerak ke nilai baru tiap sampel. Bagian yang dibuka ikut fade dan chevron-nya berputar. Tidak ada animasi terus-menerus, dan Reduce Motion tetap mematikan semuanya.

## D43. Tombol lompat Terminal meluncur dan menggulir halus

**28 Desember 2026, atas permintaan pemilik proyek.** Tombol "Jump to command start" dan "Jump to bottom" menjadi pill yang meluncur masuk dan keluar (180 ms, tanpa fade, sesuai D16). Klik keduanya menggulir daftar block dengan halus (280 ms) sampai tujuan; jarak yang lebih dari satu setengah layar dilompati lebih dulu. Scroll manual membatalkan gerak, dan Reduce Motion membuatnya langsung. Ini pengecualian D16 untuk daftar block; grid live tetap tanpa animasi.

## D44. Predictive echo di Terminal

**28 Desember 2026, atas permintaan pemilik proyek.** Saat mengetik langsung ke grid lewat koneksi lambat, huruf digambar bergaris bawah sebelum server menjawab, mengikuti gagasan mosh. Prediksi baru tampil setelah server meng-echo satu huruf di baris yang sama dan delay echo-nya minimal 30 ms, sehingga prompt password tidak pernah menampilkan ketikan. Enter, tombol kontrol, escape sequence, resize, gerak kursor dari output lain, echo yang salah, atau echo lebih dari 3 detik mengulang dari awal. Program layar penuh tidak diprediksi. Deteksi SSH tidak dipakai karena tidak selalu tersedia; shell lokal menjawab terlalu cepat untuk memicunya. Kodenya ada di `crates/rakit-terminal/src/predict.rs`.

## D45. Prototipe background ASCII Rosette

**28 Desember 2026, atas permintaan pemilik proyek.** Terminal Background mendapat satu pilihan beranimasi, ASCII Rosette, sekitar 10 fps. Animasi hanya jalan saat window aktif dan background terlihat; di belakang, saat tersembunyi, atau saat Reduce Motion aktif ia berhenti. Ini pengecualian dari D16 dan dari aturan tanpa animasi terus-menerus. Motif SVG tetap diam. Pilihan ini tetap prototipe sampai biaya CPU dan `phys_footprint` diukur pada build release. Kodenya ada di `crates/rakit-app/src/background/ascii.rs`.

Hasil pilot (release, `ab0da2c` + perubahan lokal, daya AC, satu pane kosong, 3 run, sampel 30 detik): window depan 5,9–6,4% satu core dengan rosette, 0,5–8,9% tanpa (baseline tidak stabil). Window belakang 0,5% untuk keduanya pada run yang fokusnya benar-benar pindah. `phys_footprint` 69–78 MB dengan rosette, 62–75 MB tanpa. `WindowServer` tidak diukur.

## D46. Terminal Background: Custom Image, ASCII Rosette, dan Off

**28 Desember 2026, atas permintaan pemilik proyek.** 81 motif SVG dihapus, sehingga bagian D45 tentang motif SVG diam tidak berlaku lagi. Nilai `backgroundAnimation` lama menampilkan ASCII Rosette tanpa menulis ulang `settings.json`; Off dan opacity 0% tetap menyembunyikan background.

ASCII Rosette diperkecil (font maksimal 9 pt, dari 14), berjalan sekitar 11 fps (tick 90 ms, sempat 4 fps), dan berhenti setelah 30 detik tanpa input keyboard atau mouse. Output terminal tidak dihitung sebagai input. Angka CPU di D45 diukur pada 10 fps dan ukuran lama; konfigurasi ini belum diukur ulang.

## D47. 35 animasi ASCII

**28 Desember 2026, atas permintaan pemilik proyek.** Terminal Background menawarkan 35 animasi ASCII, ASCII Rosette salah satunya, selain Custom Image dan Off. Semuanya memakai timer, ukuran, dan aturan berhenti yang sama (D46). Tiap animasi adalah fungsi murni dari waktu di `crates/rakit-app/src/background/patterns.rs`, tanpa state tersimpan. Biaya CPU per animasi belum diukur; pola yang mengisi banyak sel, seperti Plasma dan Clouds, kemungkinan lebih berat daripada Rosette.


## D48. Tawaran simpan host setelah `ssh` manual

**29 Desember 2026, atas permintaan pemilik proyek.** Setelah `ssh` yang diketik manual berhasil login, pane menawarkan menyimpan host ke vault. Password tidak pernah diambil dari input login. Command dengan opsi yang tidak bisa disimpan di vault tidak ditawari. **Jangan tanya untuk host ini** disimpan di `ssh-ignored.json` di root profil (maksimal 200 entri). Untuk membatalkannya, hapus entri dari file itu.

## D49. `ssh` manual memakai password vault

**29 Desember 2026, atas permintaan pemilik proyek.** `ssh user@host` yang diketik di shell lokal memakai password host tersimpan lewat askpass, tanpa mengetikkannya ke terminal.

- User harus disebut di command dan sama dengan host tersimpan. Alamat dan port juga harus cocok. Command dengan opsi yang tidak bisa disimpan di vault (D48) tidak memakai password.
- Env askpass hanya dipasang pada proses `ssh` itu. Socket hanya melayani anak proses tersebut, dan proses itu harus anak shell pane. Password tersimpan diberikan sekali.
- Saat password dipakai, `StrictHostKeyChecking=ask` dipaksakan seperti pada host tersimpan. Berbeda dari tab vault, metode login lain (kunci, agent) tetap dicoba lebih dulu.
- Password yang ditolak diminta ulang di terminal. Belum ada tombol untuk mematikan perilaku ini.

## D50. Pertanyaan OpenSSH tampil sebagai dialog

**29 Desember 2026, atas permintaan pemilik proyek.** Konfirmasi host key, password, passphrase, dan kode verifikasi tampil sebagai dialog di pane, untuk `ssh` manual maupun host tersimpan.

- Jawaban hanya disimpan di memori, diteruskan ke OpenSSH lewat askpass, dan tidak ditulis ke disk. Password yang diketik di dialog disimpan sementara di memori. Bila login berhasil, tawaran D48 mengisikannya (tersamar) ke form host, juga untuk host tersimpan yang belum punya password. Password baru ditulis ke disk saat pengguna menyimpan form.
- Batal (atau Escape) mengakhiri percobaan login.
- Jalur yang tidak memakai dialog tetap bertanya di terminal: jump host, `ssh` dengan `RemoteCommand` atau multiplexing kustom, `command ssh`, SFTP, dan Port Forwarding.

## D51. Fokus composer sedikit diperhalus

**29 Desember 2026, atas permintaan pemilik proyek.** Border dan glow `accent` saat fokus (D39) tetap ada, tetapi lebih tipis: border sekitar 56% dan glow sekitar 14%.

## D52. Cahaya sekali putar saat composer fokus

**29 Desember 2026, atas permintaan pemilik proyek.** Setiap kali composer mendapat fokus, seberkas cahaya `accent` mengelilingi bordernya sekali (700 ms), lalu diam. Ini pengecualian dari D16. Tidak ada animasi terus-menerus, sehingga D39 tetap berlaku, dan Reduce Motion mematikannya. Biaya CPU belum diukur.

## D53. Shell (PS1) menggunakan editor composer di samping prompt

**29 Desember 2026, atas permintaan pemilik proyek.** RaKit mempertahankan prompt dan output asli di grid. Saat shell terintegrasi siap, editor composer muncul di posisi kursor tanpa kartu D39. Editor berbagi pintasan dan jalur pengiriman dengan composer biasa. Program interaktif, layar alternatif, dan sesi tanpa penanda prompt tetap menerima input PTY. Perlakuan khusus agent di D21 tetap berlaku.

Profil dengan nilai `shell` memakai editor ini. Pilihan Shell (Raw) memakai nilai `raw` pada pengaturan yang sama untuk pengguna yang membutuhkan pemrosesan setiap ketikan oleh shell. Pendekatan ini mengikuti pemisahan prompt dan editor di Warp. Implementasi memakai komponen RaKit sendiri.
