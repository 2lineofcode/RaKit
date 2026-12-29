# Inventaris fitur

Daftar ini menjelaskan cakupan RaKit dan status verifikasinya. Sebuah baris selesai bila alurnya berjalan dari entry point normal aplikasi, punya tes, dan batasannya tercatat.

Status: ⬜ belum · 🟨 sebagian · ✅ terverifikasi

## Linux
- Jendela Linux memakai ID yang sama dengan peluncur desktop. Pada X11, ikon RaKit 64×64 dan WM_CLASS sudah diverifikasi melalui `xprop` saat `make run`. Tes instalasi memeriksa ikon dan StartupWMClass. Tampilan dock Wayland belum diverifikasi.
- Shell lokal Linux menonaktifkan Instant Prompt Powerlevel10k agar pesan autocomplete dan prompt pertama langsung sampai ke terminal. Tema tetap dimuat.
- Bilah tab mengikuti tepi kiri jendela. Terminal memilih font monospace yang tersedia bila font pilihan tidak terpasang, tanpa mengubah preferensi tersimpan.

🟨 Dukungan eksperimental. Build debug dan pembukaan jendela X11 diuji pada Ubuntu 22.04 x86_64 dengan profil terpisah. Terminal menjalankan Zsh, lalu aplikasi keluar normal. Backend Wayland ikut dikompilasi, tetapi belum diuji di sesi Wayland. Status fitur di bawah tetap merujuk ke macOS.

- Tes lokal mencakup PTY, resize, penghentian proses anak, Notes, Explorer, SFTP lokal, askpass, pratinjau file, Ping loopback, dan Local Ports. SSH ke server nyata belum diverifikasi.
- System Monitor membaca CPU, RAM, swap, tekanan memori (PSI), penyimpanan, jaringan, waktu mulai proses dan jumlah byte baca/tulis dari Linux. PSI memakai persentase waktu tunggu selama sepuluh detik terakhir dengan ambang peringatan 1% dan kritis 10%. Penghentian proses menggunakan pidfd dan dibatasi ke proses pengguna sendiri.
- System Monitor mengelompokkan aplikasi dan mengambil ikon dari jendela X11 yang menyediakan PID dan ikon. Lokasi executable dapat dibuka di pengelola file. Di Linux dengan glibc, RaKit juga dapat mengembalikan memori bebas ke sistem.
- Sensor bergantung pada sysfs dan, untuk NVIDIA, `nvidia-smi`. Kolom tanpa sumber data tetap kosong. CPU time share menunjukkan porsi waktu CPU di antara proses yang terlihat. Est. CPU W membagi daya CPU menurut porsi itu. Angka ini perkiraan dan tidak setara dengan Energy Impact macOS.
- Quake memakai hotkey global X11, posisi tengah atas dan ukuran sesuai pengaturan. Di Wayland, aktifkan secara manual dan izinkan pintasan melalui portal GlobalShortcuts jika tersedia. Kompositor mengatur posisi jendela dan dukungan blur. RaKit membaca preferensi animasi GNOME saat dibuka.
- Baki sistem memakai StatusNotifier melalui D-Bus. Menu menampilkan statistik CPU, memori dan jaringan. Saat baki aktif, X11 mendukung sembunyikan dari taskbar dan tutup ke baki. Di Wayland, RaKit meminta jendela diminimalkan. Ikon baki dan aktivasi hotkey belum diuji langsung.
- Menu konteks Notes dan SFTP mendukung navigasi keyboard. Hasil kueri memakai pengurutan teks ICU sesuai bahasa. Pengaturan font menyaring pilihan yang tidak terpasang. X11 mendukung pilihan Alt kiri atau kanan, sedangkan Wayland memperlakukan keduanya sama. RaKit mencegah pengulangan pintasan Super. Input database memakai Ctrl+A, Ctrl+C dan Ctrl+Enter.
- **Network Tools → Perangkat Lokal** menampilkan entri ARP dan Neighbor IPv6 dari `iproute2`, termasuk alamat IP, MAC, antarmuka dan status kernel. Nama berasal dari `/etc/hosts` atau pencarian balik cache mDNS melalui `resolvectl --network=no` untuk 256 entri pertama. Daftar diperbarui tiap lima detik selama tab terlihat. Perangkat yang belum tercatat tidak akan muncul dan entri lama tidak membuktikan perangkat masih aktif. **Local Ports** menampilkan soket TCP/UDP komputer sendiri.
- Traceroute memakai paket sistem atau `~/.local/bin/traceroute`. IP Scanner dan Port Scan belum tersedia di Linux.
- Target Linux mencakup pemantau perubahan, instalasi per pengguna, dan paket Debian melalui `make bundle-linux`. Tes Git Linux mencakup rebase, perlindungan indeks konflik, penanda HEAD dan diff merge pada Git 2.34.1. Pengujian riwayat remote memakai simulasi lokal. Saat unduhan SFTP akan menimpa file lokal di Linux, isi tujuan diperiksa saat pratinjau dan sebelum penggantian.

## Fase 0

Fondasi lokal sudah mencakup PTY, hook zsh, dan scrollback padat 20.000 baris. Uji awal mencakup input zsh, vim, less, htop, peluncuran Claude Code, cleanup, dead key, aksen, reflow, seleksi, dan pencarian. Pengujian CJK serta benchmark resmi masuk tahap validasi.

[Pilot Linux](benchmark.md#pilot-linux-29-desember-2026) mencakup input composer dan TUI, output panjang, scroll, tab, split, dan cleanup. Worker PTY mengurangi pemeriksaan saat diam. Decoder melewatkan pencarian penanda integrasi pada potongan yang pasti bebas penanda. Scrollback memakai ulang daftar gaya saat mengarsipkan baris dan menghindari reset ganda saat latar sel baru sudah sesuai.

## Fase 1: Terminal inti

| Fitur | Status |
| --- | --- |
| PTY lokal zsh login/interaktif, `ZDOTDIR` pengguna, cwd, cleanup proses turunan | 🟨 |
| Grid: ANSI, truecolor, Unicode lebar dan gabungan, alternate screen, scrollback 100–20.000 | 🟨 |
| Balasan DSR/DA/OSC, bracketed paste, mode keyboard aplikasi, mouse tracking | 🟨 |
| Input langsung ke TUI, IME, Option as Meta | 🟨 |
| Composer: multiline, soft wrap, Undo/Redo, submit terserialisasi, draft per pane | 🟨 |
| Command block: cwd, durasi, exit, salin, lipat, sticky header | 🟨 |
| Seleksi, salin, tempel, Smart Select, tautan | 🟨 |
| Tab dan split: maks. 4 pane per tab, 16 total, fokus arah, maximize, konfirmasi tutup | 🟨 |
| Simpan dan pulihkan layout | 🟨 |
| Shortcut default, konteks halaman, dan `keybindings.json` | 🟨 |
| Tema gelap/terang, font, ukuran, kursor | 🟨 |

Pintasan Terminal, Notes, Database, dan System Monitor mengikuti halaman aktif. Kombinasi yang sama dapat dipakai di halaman berbeda. Pintasan workspace, seperti membuka Settings atau berpindah halaman, tetap tersedia lintas halaman.

## Fase 2: Terminal lengkap

| Fitur | Status |
| --- | --- |
| Shell (PS1) dengan editor di samping prompt asli | 🟨 Tes GPUI di Linux mencakup ⌘Delete, hapus ke kanan, seleksi, Shift+Enter, potong/tempel, undo/redo, Ctrl+R dan peralihan ke program interaktif. Tampilan macOS, IME dan SSH nyata belum diverifikasi. |
| Shell (Raw) untuk plugin dan pemetaan tombol shell | 🟨 Pilihan profil diuji. Input langsung ke PTY. |
| History SQLite, prefix ↑/↓, Ctrl+R, autosuggestion | 🟨 |
| Completion: Fig statis, path, Git, Makefile, variabel, alias | 🟨 |
| Find, filter blok, bookmark, Command Timeline | 🟨 |
| Reorder tab, drag pane antar-tab, tab vertikal, pin, warna | 🟨 |
| Explorer, preview, edit, Global Search | 🟨 |
| Git: Changes, History, Branches, Stashes, Pull Requests, aksi commit | 🟨 |
| Saved Commands dan template | 🟨 |
| Command Palette dan Recent | 🟨 |
| Quake: hotkey global, animasi, fullscreen, multi-monitor | 🟨 |
| Notifikasi command panjang dan Codex; lampiran gambar agent (clipboard + Ctrl+V, D18); bar agent (D21); status agent, kirim konteks ke agent, dan command agent tambahan | 🟨 |
| Terminal Background (35 animasi ASCII, foto, Off), opacity, blur, ligatur, thin strokes | 🟨 |
| Settings lengkap, 100 tema, impor/ekspor tema, bahasa Inggris/Indonesia | 🟨 |

### Implementasi dan selisih di Fase 1 dan 2

Status 🟨 menandai fitur yang masih punya selisih atau belum menyelesaikan validasi. Tes terisolasi mencakup beberapa alur, dan sidebar Timeline sudah dibuka lewat Ctrl+3 di jendela native.

- Bahasa Indonesia: Settings → General → Language menerapkan kamus terjemahan pada UI Terminal. Teks tanpa entri terjemahan memakai bahasa Inggris. Pemeriksaan visual tiap layar masih terbuka.
- Quake: Off, Slide, Fade, dan Genie berlaku saat buka dan tutup. Reduce Motion mematikan transisi. Quake masih memakai jendela utama. Selama Quake tampil, tombol window disembunyikan dan jendela utama menjadi panel non-activating (`GPUIPanel`) supaya tetap di atas Space lain dan app fullscreen. Quake menutup sendiri saat fokus pindah ke app lain. Fokus panel, IME, fullscreen Space, dan multi-monitor menunggu verifikasi di jendela macOS.
- Terminal Background mendukung Custom Image, 35 animasi ASCII (D47), dan Off. Foto mengikuti pengaturan opasitas meski terminal kosong. Saat memilih foto, atur perbesaran (10–300%) serta posisi horizontal dan vertikal. Ruang kosong saat foto diperkecil diisi dengan warna latar terminal saat disimpan. Potongan mengikuti rasio panel saat Settings dibuka. Jika ukuran panel berubah, tepi gambar bisa terpotong lagi. Nilai motif lama menampilkan ASCII Rosette.
- Layar awal terminal kosong (D40): sapaan, folder terakhir, host SSH, command tersimpan, dan shortcut. Belum diverifikasi di GUI.
- Jendela: ukuran minimum 640 × 420 pt. Ukuran, posisi, dan layar jendela normal dipulihkan dari profil aktif saat restart.
- History menggabungkan riwayat RaKit dan ekor `HISTFILE` lokal di memori. Ctrl+R memakai pencarian fuzzy dan menampilkan direktori, durasi, serta exit code jika tersedia.
- Block: daftar virtual memakai tinggi baris yang mengikuti jarak pembatas dan header. Command Timeline ada di sidebar Explorer dengan pencarian, filter status, dan lompatan ke blok. Seleksi dan penyalinan teks dibatasi ke pane asal.
- Find: menghitung dan menavigasi hasil dari grid command yang sedang berjalan.
- Settings: Customize mengubah nama, warna tema, dan 16 warna ANSI di slot Light/Dark dengan preview sebelum Apply. Option as Meta memakai sisi tombol dari event AppKit. Kedua jalur masih perlu diuji di jendela native. Contoh input Shell (PS1) memuat teks prompt dari PTY Zsh terpisah dengan waktu tunggu terbatas. General → Appearance memuat UI font size 90–120% dengan key `general.uiFontScale`. Composer dan grid tetap memakai ukuran font Terminal. Pengaturan disimpan jika profil bisa ditulis.

- Warna tema komunitas diturunkan dengan rumus di D26.
- Git memakai toolbar ringkas. Satu kotak pencarian History mencocokkan pesan, penulis, hash (minimal 4 karakter), dan nama file; Pull Requests memakai dropdown status dan tampilan penuh saat daftar kosong. Changes memakai tampilan pohon secara default dan file baru tampil dengan nomor baris. Diff Changes tampil berdampingan dengan font terminal dan warna sintaks. Tiap sisi hanya memuat barisnya sendiri; kurva di tengah, di antara kedua kolom nomor baris, menghubungkan blok perubahan dan menyempit ke titik sisipan atau penghapusan di sisi lainnya. Warna membedakan edit, sisipan, dan penghapusan, dengan sorotan pada kata yang berubah. Baris yang tidak berubah di luar konteks diringkas menjadi satu bilah; klik bilahnya untuk membukanya, termasuk sisa file di bawah hunk terakhir. Pada file berstatus Modified, tiap bilah hunk punya **Stage hunk** (grup Unstaged) atau **Unstage hunk** (grup Staged). Keduanya hanya mengubah index, dan ditolak jika diff sudah berubah sejak ditampilkan. File baru, terhapus, atau di-rename tetap di-stage per file. Header menampilkan jumlah baris, posisi perubahan, dan panah ke perubahan sebelum atau berikutnya; strip di tepi kanan menandai letak perubahan dan bisa diklik. Geser horizontal menggeser kedua sisi bersama, sedangkan nomor baris tetap di tempat. Lebar daftar file menyesuaikan jendela sampai diatur manual. Klik ganda pada pembatas untuk kembali ke lebar otomatis. Arahkan kursor ke nama file atau folder untuk melihat jalur lengkapnya. Tiap baris commit menampilkan jenis conventional commit sebagai chip, avatar penulis, dan tanggal singkat; arahkan kursor untuk melihat judul lengkapnya. Tab dapat diganti dengan tombol panah saat bilah tab fokus. Daftar commit di History, Branches, dan Stashes meminta halaman berikutnya saat digulir mendekati akhir. Daftar commit dan branch mendukung multi-select dan navigasi keyboard. Aksi Rebase Onto, Squash/Fixup, dan Compare sudah tersambung ke backend Git. Menu commit bisa menyalin info Git lengkap dan menyimpan patch. Aksi mutasi menangkap HEAD dan ref sebelum meminta konfirmasi atau membuka form. Aksi commit memakai dialog terpusat dengan konteks branch, hash, dan dampak operasi. Squash dan Edit Commit Message memakai editor multiline yang mempertahankan draf jika operasi gagal. Stash and continue menerima pesan opsional dan menawarkan terapkan ulang secara default.
- Kotak pesan commit di Git Changes dapat membuat draf dengan provider AI yang dipilih. Permintaan berisi nama dan status hingga 32 file, dengan prioritas file staged. Draf dapat diedit sebelum pengguna menjalankan commit.
- Command Palette: fallback fuzzy memakai skor Skim. Grup SSH menampilkan host tersimpan beserta endpoint dan mendukung koneksi serta Recent. Grup Notes membuka catatan dan grup Database membuka profil koneksi. Profil yang bisa ditulis juga menyediakan aksi New SSH host dan New note. Grup Terminal berisi New Tab, Split Right, Split Down, Maximize Pane, dan Close Pane beserta shortcutnya. Tab dengan satu pane yang masih kosong menampilkan petunjuk split di pojok kanan atas, yang bisa diklik untuk membelah pane. Keduanya belum diperiksa di jendela native.
- Output block: baris logis panjang mengikuti lebar pane hingga batas retensi blok. Find menuju baris visual yang memuat hasil. Command yang sedang berjalan memakai grid terminal. Tautan HTTP(S) teks dan OSC 8 dapat dibuka dari klik atau menu konteks.
- **Settings → Terminal → Input** berlaku untuk tab dan koneksi baru. **Shell (PS1)** menampilkan prompt asli di grid. Saat prompt terintegrasi siap, editor memakai fitur composer untuk seleksi, navigasi kata dan subkata, riwayat, saran, completion, warna sintaks dan pasangan tanda baca. ⌘Delete menghapus ke awal baris, Fn+⌘Delete ke akhir baris. Shift+Enter membuat baris baru. Saat melihat riwayat output di atas prompt, Enter pertama menampilkan kembali draf tanpa menjalankannya. Perintah yang dikirim mengikuti aturan riwayat composer. **Shell (Raw)** meneruskan ketikan langsung agar widget dan completion shell dapat mengolahnya. Kedua mode mempertahankan output di grid.
- Composer: shortcut Ctrl+R dan Ctrl+Space mengikuti override. Option+. mengambil argumen terakhir saat Option as Meta aktif. Smart Select berlaku di composer dan output blok. Home/End menuju batas draft. Shift+End, Cmd+Shift+→, Ctrl+E, Cmd+Backspace, dan Cmd+Delete memakai batas baris logis. Ctrl+U dan Ctrl+K memotong baris logis untuk Ctrl+Y. Saran inline tampil di semua baris dan membungkus dari kiri; composer ikut membesar. Lebar bungkus dan saran yang tampil dari riwayat SSH belum diuji langsung. Composer menyusut dan naik kembali saat command berjalan dan selesai.
- Explorer: Enter membuka preview file yang dipilih dari hasil ⌘F. Drop dari Finder ke folder menyalin file ke situ sebagai tambahan native.
- Completion: heredoc menahan completion pada delimiter dan isi. Command substitution, backtick, dan process substitution memakai konteks perintah terdalam. Host untuk `ssh` diambil dari profil tersimpan, `~/.ssh/config` dan `known_hosts` di Mac ini. Di composer SSH, target Makefile dan alias Git dibaca dari server.
- Panel preview membuka beberapa file dalam tab per terminal. Klik tab untuk berpindah atau seret ke tab lain untuk mengubah urutan tanpa mengganti file aktif. Titik menandai draf dan × menutup tab tersebut. Menu File terbuka memudahkan pemilihan tab di panel sempit. Jika isi file tetap sama, editor mempertahankan posisi kursor dan riwayat undo. Penyimpanan berjalan per file. Tab yang sedang disimpan baru bisa ditutup setelah proses selesai. Saat aplikasi dibuka ulang, susunan pane dan tab lokal dipulihkan.
- Satu terminal bisa memiliki sampai 16 pane preview. Seret pegangan di kiri header untuk memindahkan satu pane beserta semua tabnya. Tepi pane tujuan membagi area itu, sedangkan tepi terluar membagi seluruh area kerja. Sorotan menunjukkan tujuan dan Escape membatalkan pemindahan.
- Seret satu tab ke tepi untuk memisahkannya atau ke tengah maupun baris tab preview lain untuk menggabungkannya. Tunggu penyimpanan selesai sebelum memindahkan satu tab ke pane lain. Seret pembatas untuk mengubah ukuran dan klik ganda pada header untuk memperbesar atau mengembalikan pane.
- Preview file: mode Source memakai lipatan dari parser editor dan shortcut Cmd+Option+[ / Cmd+Option+]. Preview gambar lokal dan SSH menampilkan dimensi piksel, Fit, dan 100%, termasuk format BMP dan ICO. Warna sintaks mengikuti tema. Mermaid dan rumus LaTeX di Markdown tampil sebagai teks (D33).
- Shell lokal: setelah shell yang sudah siap keluar, pane yang sama memulai PTY baru setelah cleanup. Draft dan blok tetap berada di pane. Output command tanpa prompt akhir disimpan di memori dengan status Unknown.
- Notifikasi: command panjang dan event Codex memakai notifikasi sistem GPUI. Event Codex dari tab lain memberi badge serta toast saat jendela aktif. Settings → Terminal → Agents menyediakan salin konfigurasi relay untuk SSH.
- Tab: tab bisa difokus dan diurutkan melalui keyboard. Saat drag, pratinjau seukuran tab mengikuti pointer, target diberi garis, dan strip menggulir di tepinya. Escape membatalkan drag. Preview dan draft melekat pada pane. Menutup pane, tab, jendela, atau aplikasi meminta konfirmasi jika ada draft file.

### Validasi fase 1 dan 2 (26 Desember 2026)

`cargo test --workspace --locked`: 460 lulus. Alur utama tiap baris Fase 1 dan 2 (kecuali Quake, notifikasi, dan agent) sudah dijalankan di jendela native dengan profil terisolasi. Semua baris tetap 🟨 karena masing-masing masih punya bagian yang belum diverifikasi.

Belum diverifikasi di jendela:

- IME (termasuk CJK) dan Option as Meta.
- Quake, notifikasi, dan alur agent.
- Restart shell setelah `exit`, batas scrollback dan reflow, batas 16 pane, buka tautan, Smart Select, override `keybindings.json`.
- Font, ukuran, kursor, opacity, blur, foto latar, impor/ekspor tema, ligatur, thin strokes.
- Completion path/variabel/alias, prefix ↑, bookmark, New file, preview gambar, Stashes dan sebagian aksi Git, edit/hapus Saved Command, Recent di Palette.

Batasan yang diketahui:

- Keypad application mode tidak didukung. Paste membuang karakter ESC di dalam isi bracketed paste.
- Batas draft 64 KiB diperiksa saat tempel dan submit, bukan saat mengetik.
- cwd pane tidak dipulihkan saat restart, sesuai format layout. Layout yang gagal dimuat hanya memberi pemberitahuan.
- Command berawalan spasi tidak pernah disimpan ke history. Find dan filter memakai regex Rust.
- Delete lokal memeriksa identitas file tepat sebelum memanggil `/usr/bin/trash`, tanpa folder staging.
- Palette tidak punya Retry. Recent untuk catatan memakai path atau judul.
- Quake memakai jendela utama. Notifikasi tidak memakai suara khusus. Blur hanya aktif/nonaktif.
- Command agent tambahan hanya dikenali di sesi lokal.
- "lines", "Version", dan placeholder pencarian Settings belum ikut bahasa yang dipilih.

## Fase 3: SSH

| Fitur | Status |
| --- | --- |
| Vault host, file kata sandi, askpass, urutan host | 🟨 |
| Terminal SSH, integrasi Bash/Zsh, SSH manual, reconnect | 🟨 |
| History, completion, Explorer, Git, dan lampiran gambar lewat SSH | 🟨 |
| Port forwarding loopback | 🟨 |
| SFTP dua panel, antrean, remote ke remote | 🟨 |
| Tawaran simpan host setelah `ssh` manual berhasil | 🟨 |

- Vault SSH dibuka lewat ⌥3, menu workspace, atau Command Palette. Tab Host memiliki pencarian termasuk port eksplisit, urutan kartu dengan drag atau Alt+↑/↓, serta draft dan konfirmasi Remove yang bertahan saat halaman ditutup. Fokus kembali ke kontrol terakhir yang masih tersedia. "Buka di SSH" dari Network Tools mengisi pencarian bila alamat sudah tersimpan. Tes profil terisolasi meliputi tambah, edit, hapus, urutan SQLite dan rollback kredensial dengan penyimpanan tiruan. Terminal SSH, SFTP, dan Port Forwarding berbagi file kata sandi (D34). Password dari Keychain Native lama perlu diisi ulang lewat Edit host. Layout campuran lokal dan SSH dipulihkan bersama tab dan split-nya.
- Tawaran simpan host (D48): muncul setelah shell server siap, dan **Simpan** membuka form host yang sudah terisi. Tidak muncul bila host sudah tersimpan, profil hanya-baca, shell server bukan Zsh atau Bash 4.4+, atau command memakai `-i`, `-J`, `-F`, `-o`, `-b`, `-c`, `-m`, opsi yang ditulis menempel (`-p2222`), atau URI `ssh://`. Tes mencakup wrapper Zsh dengan klien tiruan, parsing target, dan daftar abaikan. Bar dan form belum diperiksa di jendela native.
- `ssh user@host` manual memakai password host tersimpan (D49). Tes mencakup wrapper Zsh dan askpass dengan klien tiruan, serta aturan pencocokan. Belum diverifikasi dengan OpenSSH dan server sungguhan, maupun di macOS.
- Pertanyaan OpenSSH tampil sebagai dialog di pane (D50). Tes memakai klien tiruan. Teks prompt host key dan password sudah dicocokkan dengan OpenSSH 8.9 lewat `sshd` loopback. Tampilan dialog belum diperiksa di jendela native.
- Kartu di tab Host tersusun dalam grid yang menyesuaikan lebar jendela. GPUI hanya membuat kartu untuk baris yang diperlukan saat tampilan digulir. Tes navigasi mencakup 500 host. Tombol panah memindahkan fokus antar kartu, dan Home/End menuju host pertama atau terakhir.
- Port Forwarding menampilkan grid kartu tunnel yang menyesuaikan lebar jendela. Setiap kartu memuat alamat lokal, tujuan, status, serta aksi Start/Stop, Edit, Remove, dan pengurutan. Escape menutup dropdown host dan mempertahankan draft tunnel. Polling berhenti saat tampilan tersembunyi, sementara tunnel tetap aktif. Uji loopback melewatkan HTTP melalui tunnel dan memeriksa bahwa listener dilepas setelah Stop dan penutupan backend.
- SFTP memuat dua panel, operasi file, drag antar-panel, menu konteks AppKit, peran tabel untuk aksesibilitas, tooltip shortcut, preview, dan antrean serial. Uji loopback mencakup upload, download, konfirmasi overwrite dan relay melalui dua koneksi SSH. Tes SFTP lokal juga mencakup pembatalan, operasi file, dan isolasi token panel. Jika jalur transfer terputus, worker menutup koneksi transfer dan mencoba menghapus file `.part` milik job lewat koneksi baru ke tujuan. Jika tujuan masih tidak tersedia, penghapusan dicoba lagi saat tujuan tersambung selama aplikasi masih berjalan. Uji loopback memastikan pembatalan menghapus file parsial, termasuk saat koneksi cleanup pertama gagal dan tujuan baru tersambung kemudian. Antrean cleanup tersimpan di memori.
- Quit dari aplikasi membatalkan transfer dan koneksi SFTP yang sedang dibuka, menghentikan tunnel, serta menunggu worker Terminal sebelum memanggil Quit GPUI. Hook GPUI tetap menjadi jalur cadangan saat aplikasi keluar lewat jalur lain.
- SSH manual dari Terminal mendukung `ssh host` dan opsi interaktif yang dikenali. Autentikasi dan banner masuk lewat PTY. Setelah prompt Zsh atau Bash 4.4+ siap, composer dan command blocks kembali tersedia di pane yang sama. `exit` atau login gagal mengembalikan prompt lokal. Remote command, tunnel, multiplexing kustom, dan `command ssh` tetap mengikuti OpenSSH biasa.
- Composer SSH menolak baris Bash di atas 1.023 byte dan mempertahankan draft. Input Zsh panjang, multiline, atau bertab dikirim setelah widget Zsh menyatakan siap. Composer membersihkan draft setelah shell mengonfirmasi penerimaan dan ZLE menutup editor. Timeout, pembatalan, dan perubahan koneksi mempertahankan draft. Uji loopback mencakup draft 60 KiB dengan Unicode, tab, dan baris yang diawali `~.`.
- Predictive echo (D44): di koneksi lambat, ketikan langsung ke grid digambar bergaris bawah sebelum server menjawab. Diuji ke server nyata dengan ping sekitar 200 ms lewat test terminal; belum diperiksa lewat tampilan app.
- Layar koneksi SSH menampilkan tahap yang diamati dan waktu berjalan. SSH manual dapat melaporkan pemeriksaan konfigurasi, pembukaan koneksi, dan startup shell remote. Tab dari vault melaporkan persiapan PTY dan pembukaan koneksi. Saat output autentikasi atau banner tiba, area terminal langsung terlihat dan tetap menerima input.
- SSH manual dan host tersimpan memakai integrasi Zsh atau Bash 4.4+ dan channel privat dari koneksi pane. Di composer SSH, riwayat RaKit di SQLite dibedakan menurut shell, pengguna, dan host yang dilaporkan sesi terintegrasi. Ekor file history shell di server ditambahkan ke memori. Completion membaca katalog shell, path dan ref Git remote.
- Explorer menampilkan pohon, penanda status Git dan preview teks. Seret file atau folder ke terminal sesi asal untuk menyisipkan path ber-quote. Pencarian nama dan isi (perlu ripgrep di server), penyuntingan dan simpan, aksi file, serta preview gambar sampai 8 MB tersedia. Uji loopback membaca Explorer dan Git setelah membuka ulang sesi tersimpan dan melalui SSH manual. Lampiran agent dikompres lalu diunggah lewat subsystem SFTP pada koneksi pane. Batas input 16 MiB per batch masih dihitung sebelum kompresi.
- Git membuka Changes, History, Branches, Stashes dan Pull Requests untuk repo remote. Changes mendukung diff, preview file baru, stage/unstage, discard dan commit. Aksi branch, commit dan stash yang ada di UI native memakai helper Git melalui koneksi pane. Helper mutasi memerlukan Bash di server. Pull Requests memakai GitHub CLI lokal.

Rangkaian verifikasi otomatis meluluskan 276 tes library di `rakit-core`, `rakit-ssh`, dan `rakit-terminal`. Uji integrasi memakai profil sementara dan server OpenSSH loopback dengan kunci fixture. Konfigurasi klien fixture diteruskan melalui `ssh -F` di salinan build pengujian. Tes GPUI headless meliputi ⌥3, navigasi tab SSH dengan tombol panah, Escape, buka ulang, dan Quit. Interaksi AppKit, VoiceOver, dan gesture drag di jendela native masih menunggu validasi. Login dengan password, MFA, ProxyJump dan koneksi di luar loopback juga belum diuji. Status 🟨 mengikuti batas verifikasi tersebut.

## Fase 4: Network Tools, System Monitor, menu bar

| Fitur | Status |
| --- | --- |
| Ping dan riwayat insiden | 🟨 |
| Traceroute, Port Scan, IP Scanner, Local Ports | 🟨 |
| System Monitor: metrik, pohon proses, aksi proses | 🟨 |
| Menu bar: popup, latency, network speed | 🟨 |

Network Tools dibuka lewat menu aplikasi, Command Palette, atau `⌥1`. Kelima alat mendukung pengiriman host antar-alat dan ke atau dari halaman SSH, riwayat host bersama di SQLite, serta pengaturan di Settings → Network Tools. Host, riwayat, dan pengaturan dapat disimpan bila profil bisa ditulis. Tes crate `rakit-network` lulus; belum diverifikasi di jendela native maupun jaringan LAN nyata (notifikasi Ping, izin Local Network, dan nama Bonjour memerlukan bundle `.app`). Resume Ping saat startup hanya berlaku bila `ping.resumeOnStartup` tersimpan eksplisit dan profil bisa ditulis. Kelima tab memakai navigasi segmented, field bersama dan tabel tanpa garis antarbaris. Ping menampilkan aksi Tambah host berlabel serta kontrol mulai dan berhenti yang ringkas.

System Monitor dibuka lewat menu workspace, Command Palette, atau `⌥5`. Dashboard native memakai kolektor macOS untuk delapan kartu KPI, pohon proses, dan detail PID. Urutan kartu, lebar, dan visibilitas memakai tabel SQLite yang sama. Tes dengan profil terisolasi memeriksa layout tersimpan yang masih memuat kolom GPU, pembacaan metrik, detail PID, dan penghentian child uji. Pemeriksaan visual masih terbuka.

Settings → General → Menu Bar memakai key `systray`. Klik kiri membuka popup System Monitor di bawah item. Klik kanan menampilkan Open RaKit dan Exit. Latensi mengambil hasil dari Ping yang sudah berjalan. Kecepatan menjumlahkan unduh dan unggah dari adaptor `en*`. Popup membaca CPU, GPU, RAM, jaringan, dan latensi saat terbuka, dengan grafik delapan sampel dan bagian yang bisa dibuka sesuai preferensi. Ping, SSH, dan Notes bisa dibuka langsung dari bagian masing-masing. Database menampilkan ringkasan profil. Popup sudah diperiksa (tema gelap Aura, bahasa Inggris, profil terisolasi): tampilan tertutup, Top Processes terbuka, popover CPU dan RAM, menu klik kanan, serta buka dan tutup lewat klik. Popup dan jendela utama memakai turunan warna yang sama (D26). Tema terang, bahasa Indonesia, bagian Ping, SSH, Notes, dan Database dalam keadaan terbuka, VoiceOver, serta beberapa layar belum diperiksa.

## Fase 5: Notes

Editor mengurutkan penanda dan gaya Markdown saat parsing agar tiap baris hanya memeriksa rentang yang mungkin bertumpang tindih. Tes mencakup gaya bersarang yang melintasi batas baris.

| Fitur | Status |
| --- | --- |
| Explorer folder, CRUD, trash, impor, search | 🟨 |
| Editor Source, autosave, konflik disk | 🟨 |
| Live Preview termasuk edit tabel di tempat | 🟨 |
| Reading view: GFM, HTML terfilter, sorotan kode (KaTeX dan Mermaid dihapus, D33) | 🟨 |

Notes dibuka lewat `⌥2`, menu aplikasi, atau Command Palette, dan memakai folder `notes/` di profil. Tes penyimpanan dan tes render tanpa jendela mencakup penyuntingan, autosave, tabel serta fokus Explorer setelah pencarian. Uji jendela macOS dengan profil terisolasi mencakup urutan menu workspace, Live Preview, Source, Reading view, menu klik kanan macOS di editor, checklist, penyuntingan sel dan keluar dari mode edit sel, drag antarfolder, serta Quit dan buka ulang setelah edit.

Batasan yang diketahui:

- HTML terfilter diproses di Reading view dan Live Preview. Tampilan tag format mengikuti perender native, misalnya `kbd` tampil dengan gaya kode.
- Explorer menggulung selama drag di tepi daftar. Pembatalan drag dan gulir ketika pointer diam di tepi masih perlu diuji di jendela native.
- Komposisi IME, batas ukuran, dan undo tercakup dalam tes editor. Input melalui metode CJK macOS dan AI dengan provider aktif masih perlu diuji di jendela native.
- Popup menu bar menampilkan folder dan jumlah catatan langsung tanpa membaca isi Markdown.

## Fase 6: Database

Wizard Add Database Connection hanya menampilkan SQLite dan PostgreSQL.

Editor Database, pratinjau file, dan blok kode Markdown memakai Syntect untuk menjaga ukuran binary. Di pratinjau file, pelipatan mengikuti blok kurung kurawal. Eksekusi, pemilihan pernyataan, format, dan saran SQL tetap memakai jalurnya masing-masing.


| Fitur | Status |
| --- | --- |
| Vault koneksi, impor URL, katalog, struktur, diagram | 🟨 |
| Editor SQL: highlight, completion, format, snippet, file query | 🟨 |
| Grid data: virtual, edit, tambah, hapus, ekspor | 🟨 |
| SQLite, PostgreSQL | 🟨 |
| Konektor lain (dihapus, D33) | ⬜ |

Database dibuka lewat `⌥4`, menu workspace, atau Command Palette. Lingkupnya SQLite dan PostgreSQL. Workspace menampung hingga 12 tab dan menggulir deret tab agar tab yang baru diaktifkan terlihat. Pada deret tab, panah kiri dan kanan memindahkan fokus dan tab aktif. Home dan End membuka tab terluar, sementara Option dan panah menggeser urutan tab. Shift+F10 membuka menu tab yang terfokus. Tab dengan kueri aktif harus selesai atau dihentikan sebelum bisa ditutup. Close All dan Close Others menunggu penyimpanan file SQL yang berubah dan meminta konfirmasi untuk membuang perubahan jika draf belum tersimpan. Setelah penutupan, fokus kembali ke tab aktif, tombol New query, atau explorer. Klik nomor baris pada grid SQLite atau PostgreSQL untuk membuka detail dengan nilai yang dapat diseleksi dan disalin. Di grid, ⌘C menyalin seleksi teks jika ada, atau seluruh nilai sel yang terfokus.

Migrasi SQLite awal memuat tabel profil, snippet, dan target file SQL. Database memakai application ID `0x52614b74` dan versi skema `1`.

- Vault SQLite menyediakan wizard tiga langkah, tes koneksi, pindah path, ganti nama, dan hapus profil. Locate File menunggu kueri selesai sebelum mengganti path. Save & Open memakai ulang profil dengan path kanonik yang sama, termasuk profil lama yang mencatat path hanya di JSON target. Katalog bisa dibuka dari Command Palette. Explorer menyediakan filter, grup objek, menu konteks, dan navigasi keyboard. Shortcut Find mencari SQL saat editor fokus dan membuka filter objek di luar editor. Collapse all menutup filter objek, sementara Close all tersedia setelah kueri selesai. Pembatas Explorer mendukung panah, Home/End, dan reset dengan klik ganda. Tab mendukung seret untuk mengubah urutan. Tombol tambah membuka editor untuk profil SQL yang tersimpan, termasuk PostgreSQL yang belum tersambung. Nomor tab Query dihitung terpisah dari tab tabel dan diagram. Menutup koneksi menutup tampilan tabel dan diagram sambil mempertahankan draf di tab SQL hingga koneksi dipilih kembali. File SQL yang sudah dibuka tetap dapat disimpan ke lokasi asalnya. Menghapus profil menutup file SQL miliknya setelah penghapusan berhasil dan menunggu draf file tersimpan sebelum melanjutkan.
- Aksi edit grid dan skema disembunyikan pada profil yang membuka database internal RaKit, termasuk lewat alias file yang terdeteksi saat katalog dimuat. Grid mempertahankan halaman terakhir saat memuat ulang dan menahan perubahan baris serta paginasi sampai halaman baru siap. Grid memuat halaman dengan sort dan filter kolom, pilihan baris, detail dan edit sel, tambah, ubah, duplikat dan hapus baris. Form baris memfokuskan kolom wajib pertama dan kembali ke field pertama yang masih kosong saat validasi gagal. Grid mendukung salin atau ekspor CSV/TSV/JSON/Markdown. JSON memakai daftar kolom dan baris jika label kolom duplikat agar setiap nilai tetap tersedia. Tanpa seleksi atau pencarian halaman, ekspor hasil kueri lokal mencakup semua baris yang dimuat setelah sort dan filter. Jika halaman SQLite di luar halaman pertama kosong setelah dimuat ulang, grid kembali ke halaman pertama dengan sort dan filter yang sama. Pilihan jumlah baris memakai dropdown dengan nilai aktif dan dapat dioperasikan lewat keyboard. Navigasi keyboard menggulir hingga sel aktif terlihat. Escape atau klik area kosong melepas fokus sel, panah bawah kembali ke sel pertama, dan menahan Space tidak berulang kali mengubah pilihan baris. Nomor baris tetap di kiri saat menggulir horizontal dan nilai sel tersedia di tooltip. `SELECT` langsung dengan kolom yang bisa dilacak ke satu tabel memakai paginasi SQLite. Kueri yang lebih kompleks menghasilkan grid hanya-baca dengan sort dan filter di memori. Sort numerik mempertahankan presisi desimal jika semua nilai non-NULL pada kolom adalah angka. Reload mempertahankan kontrol grid ketika kolom hasil tetap sama. Header hasil SQL SQLite menampilkan tipe deklarasi dan constraint kolom asal bila tersedia, termasuk pada hasil kosong.
- Formulir baris SQLite dan PostgreSQL memeriksa batas 16.384 unit UTF-16 pada nilai yang diubah sebelum mengirimnya ke database. Jika melebihi batas, formulir mempertahankan nilai dan memfokuskan kolom terkait.
- Editor SQL menyediakan Run/Stop, eksekusi seleksi atau statement di kursor (ruang dan komentar antarstatement memilih statement sebelumnya), completion kata kunci dan nama objek SQLite serta template bawaan dengan placeholder tertaut (Tab dan Shift+Tab), Format SQL (⌘⌥F), cari dan ganti teks di editor, komentar baris (⌘/), hapus baris (⌘⇧K), pindah dan duplikat baris (⌥↑/↓ dan ⌥⇧↑/↓), alih fungsi Tab antara indentasi dan navigasi fokus (⌃⇧M), penghapusan ke batas baris SQL dengan ⌘Delete atau Fn+⌘Delete, konfirmasi perubahan data, dan pembatas tinggi yang bisa diatur lewat keyboard atau dikembalikan ke ukuran otomatis dengan klik ganda. Shortcut Run mengabaikan pengulangan dalam 300 ms untuk draf dan seleksi yang sama. Menjalankan SELECT bawaan dari tab Data menghapus sort dan filter kustom SQLite maupun PostgreSQL. Tab kueri menyimpan draf dan hasil per koneksi selama tab terbuka. Tab file SQL tetap memakai isi dokumen yang sama saat target berganti. Aksi Open in SQL editor dari tabel membuka dan menyeleksi contoh SELECT tanpa menjalankannya. Tab Data menyediakan editor di atas grid. Tab Properties menampilkan DDL, kolom, foreign key, indeks, dan trigger. DDL SQLite dan kueri view PostgreSQL dapat diseleksi dan menampilkan penanda jika dipotong pada 32.768 karakter. Tempel lewat pintasan editor dibatasi hingga 64 KiB, dengan memperhitungkan teks yang diganti.
- SQLite mendukung create table/view serta perubahan skema melalui preview dan konfirmasi. Diagram ER tersedia untuk koneksi dan tabel. File kueri dan snippet disimpan di profil. SQL AI dapat menyusun atau menjelaskan kueri dengan metadata skema yang dipilih pengguna.
- Uji jendela macOS dengan profil terisolasi mencakup membuka wizard, memilih profil lewat Command Palette, membuka katalog dan grid, pindah ke baris 101–125, mengubah ukuran halaman ke 25 baris, membuka Properties dan diagram ER, serta mengisi template selg dengan Tab dan menjalankan hasilnya. Footer dengan dropdown ringkas diverifikasi pada jendela uji standar. Dialog pemilih file diperiksa lewat simulasi GPUI untuk alur simpan, karena otomasi macOS tidak dapat mengonfirmasi pilihan file pada uji jendela.
- Format SQL sudah diuji pada contoh SELECT dengan IN dan LIMIT/OFFSET, CTE rekursif dan bertingkat, serta PRAGMA. Editor mempertahankan draf bila formatter mengubah token SQL. Cakupan formatter terbatas pada contoh yang diuji. Dropdown jumlah baris dan popup completion memakai komponen GPUI. Profil konektor yang tidak didukung tidak bisa dibuka.

Dukungan PostgreSQL mencakup wizard, explorer, grid, editor SQL, Properties, dan diagram ER. Pustaka SQL snippets memilih dialek sesuai koneksi dan membaca snippet SQLite maupun PostgreSQL dari profil. Editor dapat menyimpan dan membuka file SQL dari cabang Query serta mengganti target file antara profil SQLite dan PostgreSQL. Profil tersimpan dengan target valid dapat tampil di Command Palette dan membuka katalog tabel serta view per skema melalui TLS. Prompt koneksi menerima kata sandi sementara atau nilai kosong. Jika kata sandi sesi dihapus setelah kegagalan autentikasi, membuka profil lagi dari Explorer atau Command Palette meminta kata sandi baru. Kegagalan koneksi ditampilkan di prompt yang sama agar kata sandi dapat diisi ulang. Kata sandi sementara baru dapat dipakai ulang setelah server berhasil membuka katalog untuk target yang sama dengan profil tersimpan. Kata sandi sesi berada di memori selama koneksi terbuka. Remember password menyimpan kata sandi untuk profil dan target koneksi di file lokal (D32 dan D35). Wizard dapat menyiapkan profil PostgreSQL baru dari isian manual atau URL, menjalankan pemeriksaan koneksi, lalu menyimpan profil dengan opsi membuka koneksi. Skema dapat diciutkan dari pohon. Tiap skema mempunyai grup Tables dan Views dengan jumlah objek, filter terpisah, dan aksi muat ulang. Tombol tambah pada grup membuka form pembuatan tabel atau view PostgreSQL di skema tersebut. Form tabel mendukung primary key komposit dan form view menerima satu kueri. Properties menyediakan ganti nama tabel serta tambah, ganti nama, dan hapus kolom, dengan preview SQL dan pemeriksaan ulang versi tabel sebelum Apply. Properties juga mendukung komentar tabel dan kolom serta perubahan tipe, default, dan NOT NULL kolom. Indeks kolom biasa dan trigger per baris dapat ditambahkan, diganti, dan dihapus melalui preview dan transaksi yang sama. Form trigger merujuk fungsi trigger PostgreSQL yang sudah ada. Form foreign key mendukung tambah, ganti, dan hapus constraint, termasuk kolom komposit serta rujukan lintas skema. Cabang tabel dan view menampilkan kolom, indeks, dan trigger, serta menyediakan akses ke Data, Properties, dan editor SQL. Nama koneksi dapat diubah dari menu profil. Alamat, database, pengguna, dan pengaturan TLS pada profil dapat diubah. Profil juga dapat dihapus (D31). Perubahan pengaturan memutus koneksi aktif sebelum memakai target baru. Properties menampilkan komentar tabel dan kolom, foreign key, indeks, trigger, serta definisi view. Diagram ER dapat dibuka per koneksi atau per tabel dan memuat foreign key lintas skema, termasuk key komposit. Grid mendukung filter, sort, salin, dan ekspor. Sel dan baris dengan nilai skalar yang didukung dapat diedit pada tabel reguler dengan primary key yang didukung. Grid juga menyediakan tambah, duplikat, dan hapus baris sesuai izin koneksi. Aksi yang dapat memicu efek samping lewat trigger, rule, atau cascade dibatasi saat grid dimuat dan diperiksa kembali sebelum perubahan dijalankan. Perubahan grid memeriksa ulang versi skema. Edit, duplikat, dan hapus juga memeriksa versi tuple dan nilai primary key untuk menolak baris yang berubah. Hapus beberapa baris berlaku dalam satu transaksi. Paginasi tersedia untuk tabel dengan primary key yang seluruh kolomnya dapat dibaca dalam batas pratinjau. Preview tabel PostgreSQL memakai batas tampilan 512 KiB tanpa mengurangi jumlah baris per halaman. Baris dengan nilai yang dipotong untuk memenuhi batas menjadi hanya-baca. Preview tabel PostgreSQL menampilkan jumlah halaman saat hitung total selesai dalam 300 ms dan kembali ke awal jika halaman saat ini kosong setelah dimuat ulang. AI SQL memakai dialek PostgreSQL dan metadata kolom dari skema yang dipilih pengguna. Format SQL tersedia di PostgreSQL dan mempertahankan draf jika token berubah. Autocomplete editor PostgreSQL menawarkan skema, tabel, dan kolom pada koneksi aktif, termasuk lewat alias tabel pada klausa level atas. Saran mengikuti skema aktif, dan nama tabel tanpa skema diselesaikan mengikuti search path PostgreSQL. Saran tabel di skema lain memakai nama berkualifikasi. Pemilihan pernyataan dan autocomplete PostgreSQL memperlakukan literal dollar-quoted dan komentar bertingkat sebagai satu token. Metadata autocomplete menyimpan sampai 24 tabel dan dibuang saat katalog koneksi dimuat ulang. Editor SQL PostgreSQL menjalankan pernyataan baca dari posisi kursor atau seleksi, menampilkan hasil di grid, dan mendukung batal serta jalankan ulang. Cancel pada kueri baca mengirim permintaan pembatalan PostgreSQL ke sesi yang menjalankan kueri. Editor juga menjalankan satu INSERT, UPDATE, atau DELETE tanpa RETURNING setelah konfirmasi, lalu menampilkan jumlah baris terdampak. Jika server belum mengonfirmasi hasil commit, editor meminta pengguna memuat ulang data sebelum mencoba lagi. Hasil SELECT langsung dari satu tabel, termasuk alias kolom, mendukung edit, hapus, dan duplikat saat seluruh primary key yang didukung ikut dipilih dan akun punya izin terkait. Duplikasi menyalin nilai kolom yang tidak ditampilkan langsung dari baris sumber. Header hasil SQL PostgreSQL menampilkan tipe keluaran dan constraint kolom asal bila tersedia, termasuk pada hasil kosong. Hasil SELECT langsung dari tabel biasa dengan primary key lengkap memakai paginasi, sort, dan filter di server, termasuk untuk akun yang hanya bisa membaca. Penghitungan total dibatasi 300 ms agar tombol pindah halaman tetap tersedia saat total belum diketahui. ORDER BY dapat memakai alias atau kolom sumber yang tidak ditampilkan. Di tab Data, LIMIT menentukan ukuran halaman dan OFFSET menentukan awal halaman. Pager memperbarui pernyataan yang masih ada di editor. Di tab Query, LIMIT dan OFFSET membatasi hasil yang ditelusuri. Validasi server PostgreSQL masih terbuka.

## Fase 7: AI dan distribusi

| Fitur | Status |
| --- | --- |
| Provider OpenAI-compatible dan Codex CLI | 🟨 |
| Tanya AI, Jelaskan error, saran command | 🟨 |
| AI Catatan dan AI SQL | 🟨 |
| Bundle dan DMG macOS dengan tanda tangan ad-hoc | 🟨 |
| Penandatanganan distribusi dan notarization | ⬜ |

Bundle macOS untuk dev dan rilis memakai `crates/rakit-app/assets/app-icon.icns` untuk ikon Dock dan Finder.
DMG rilis memakai kompresi LZMA. Pada build release, panic langsung menghentikan proses.

Terminal AI mendukung OpenAI-compatible API dan Codex CLI di Settings → AI. API key disimpan di root profil aktif (D23 dan D35). Untuk konfigurasi pengembangan lewat lingkungan, isi `RAKIT_TERMINAL_AI_URL` dengan URL dasar API HTTPS (misalnya URL sampai `/v1`) atau HTTP untuk IP loopback. Isi `RAKIT_TERMINAL_AI_MODEL` dengan nama model. Bila diperlukan, `RAKIT_TERMINAL_AI_KEY_FILE` menunjuk file kredensial biasa dengan path absolut dan izin baca khusus pemilik. Aktifkan `RAKIT_TERMINAL_AI_HINTS=1` dan **Autosuggestions** untuk menerima saran command setelah prompt siap.

Dengan **Autosuggestions** aktif, RaKit menawarkan hingga lima kandidat saat composer kosong. **Alt+↑/↓** (Option+↑/↓ di macOS) berpindah kandidat. **→** mengisi composer tanpa menjalankan perintah. Mengetik, berpindah fokus, atau menekan Escape membatalkan saran. Urutan pencariannya sebagai berikut.

1. Setelah exit 127, RaKit mencari kesalahan satu huruf atau pertukaran dua huruf bersebelahan dari katalog shell dan executable di `PATH` lokal. SSH hanya memakai katalog sesi remote. Pencarian dibatasi waktu dan ukuran direktori. Untuk kegagalan lain, RaKit memeriksa subcommand dari spesifikasi CLI bawaan, termasuk yang bertingkat. Nama yang disarankan pesan error seperti `Did you mean` harus ada di katalog atau spesifikasi. Urutan kandidat mempertimbangkan saran CLI, riwayat sukses, lalu jenis kesalahan dan jarak tombol QWERTY. Argumen sederhana dipertahankan.
2. Prediksi lokal memeriksa sampai 512 entri terbaru, terpisah menurut host. Maksimal 25 pasangan dengan command, direktori, dan status keluar awal yang sama dipakai jika command berikutnya berhasil dalam direktori yang sama dan dijalankan dalam sepuluh menit. Diperlukan minimal dua contoh dan frekuensi kandidat minimal 25%. Pane aktif dipisahkan. Riwayat tersimpan tidak memiliki ID sesi sehingga urutan lama hanya perkiraan. Prediksi membatasi argumen dan memeriksa ketersediaan command.
3. Jika tidak ada kandidat lokal, RaKit dapat meminta saran AI sesuai pengaturan. Nama executable diperiksa di shell aktif dan subcommand yang tidak dikenal oleh spesifikasi disaring. Koreksi dan prediksi lokal tetap berfungsi saat AI mati.

Saat composer kosong, AI mempertimbangkan hingga lima command yang dikenali di direktori dan sesi yang sama, termasuk status keluar dan ringkasan saran sebelumnya. Jika konteks lemah, AI diminta membiarkan composer kosong. RaKit menyaring `pwd`, `whoami`, `ls` tanpa target khusus, jawaban `NONE`, serta saran yang sama dengan ringkasan command atau saran dalam jendela tersebut. Variasi tampilan `git status` dianggap sama. `git diff --staged` setara dengan `git diff --cached`. Setelah pengguna mengetik, pelengkapan awalan melewati entri riwayat yang tercatat gagal. Riwayat lengkap tetap tersedia lewat ↑ atau Ctrl+R. Filter diuji dengan jawaban sintetis. Kualitas saran provider nyata belum diverifikasi.

Ketik `?? ` di awal composer untuk bertanya. Konteks tambahan nonaktif pada awalnya. Saat konteks aktif, cuplikan command terakhir yang tersedia dapat disunting sebelum dikirim. **Explain error** di header dan menu blok gagal juga membuka peninjauan cuplikan. Saran otomatis hanya membawa nama command dan subcommand yang dikenal, exit code, penanda lingkungan, dan kategori hasil tetap. Jawaban tampil sebagai Markdown yang dapat disalin dalam pane. Tautan, gambar, dan HTML balasan dinonaktifkan. Konteks percakapan dibatasi pada direktori serta sesi yang sama.

Cuplikan proyek lokal bisa diikutsertakan dengan persetujuan terpisah dan dibatasi pada file teks yang relevan. Codex App Server dipakai ulang untuk thread sementara pada sesi aplikasi. Transport HTTP dan Codex memiliki fixture lokal. Alur GPUI dengan provider sungguhan belum diuji.

## Di luar scope

Sengaja tidak ada: HTTP Check, Network Info, Quick Diagnose, Network Monitor, Speedtest, DNS Lookup, footer metrik, sidebar aplikasi. Mode browser, konektor database lain, dan "AI Agent" juga di luar scope.
