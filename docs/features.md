# Inventaris fitur dan paritas

Daftar ini adalah definisi "seluruh fitur RaKit". Sebuah baris selesai bila alurnya berjalan dari entry point normal aplikasi, tes lamanya sudah ikut dipindahkan, dan perbedaan perilakunya tercatat. Detail kontrak tetap berada di panduan RaKit lama; kolom Acuan menunjuk ke `docs/features/` di sana.

Status: ⬜ belum · 🟨 sebagian · ✅ setara

## Fase 0

Fondasi lokal sudah mencakup PTY, hook zsh, dan scrollback padat 20.000 baris. Uji awal mencakup input zsh, vim, less, htop, peluncuran Claude Code, cleanup, dead key, aksen, reflow, seleksi, dan pencarian. Pengujian CJK serta benchmark resmi masuk tahap validasi.

## Fase 1: Terminal inti

| Fitur | Acuan | Status |
| --- | --- | --- |
| PTY lokal zsh login/interaktif, `ZDOTDIR` pengguna, cwd, cleanup proses turunan | terminal/README | 🟨 |
| Grid: ANSI, truecolor, Unicode lebar dan gabungan, alternate screen, scrollback 100–20.000 | terminal/README | 🟨 |
| Balasan DSR/DA/OSC, bracketed paste, mode keyboard aplikasi, mouse tracking | terminal/README | 🟨 |
| Input langsung ke TUI, IME, Option as Meta | terminal/input-warp-parity | 🟨 |
| Composer: multiline, soft wrap, Undo/Redo, submit terserialisasi, draft per pane | terminal/input-warp-parity | 🟨 |
| Command block: cwd, durasi, exit, salin, lipat, sticky header | terminal/README | 🟨 |
| Seleksi, salin, tempel, Smart Select, tautan | terminal/README | 🟨 |
| Tab dan split: maks. 4 pane per tab, 16 total, fokus arah, maximize, konfirmasi tutup | terminal/workspace-warp-parity | 🟨 |
| Simpan dan pulihkan layout | terminal/README | 🟨 |
| Shortcut default dan `keybindings.json` | settings | 🟨 |
| Tema gelap/terang, font, ukuran, kursor | settings | 🟨 |

## Fase 2: Terminal lengkap

| Fitur | Acuan | Status |
| --- | --- | --- |
| Mode input Shell (PS1) | terminal/README | 🟨 |
| History SQLite, prefix ↑/↓, Ctrl+R, autosuggestion | terminal/input-warp-parity | 🟨 |
| Completion: Fig statis, path, Git, Makefile, variabel, alias | terminal/input-warp-parity | 🟨 |
| Find, filter blok, bookmark, Command Timeline | terminal/workspace-warp-parity | 🟨 |
| Reorder tab, drag pane antar-tab, tab vertikal, pin, warna | terminal/README | 🟨 |
| Explorer, preview, edit, Global Search | terminal/README | 🟨 |
| Git: Changes, History, Branches, Stashes, Pull Requests, aksi commit | terminal/git | 🟨 |
| Saved Commands dan template | terminal/README | 🟨 |
| Command Palette dan Recent | terminal/README | 🟨 |
| Quake: hotkey global, animasi, fullscreen, multi-monitor | terminal/README | 🟨 |
| Notifikasi command panjang dan Codex; lampiran gambar agent (clipboard + Ctrl+V, D18); bar agent (D21); status agent, kirim konteks ke agent, dan command agent tambahan | terminal/README | 🟨 |
| Terminal Background (81 motif, foto), opacity, blur, ligatur, thin strokes | settings | 🟨 |
| Settings lengkap, 100 tema, impor/ekspor tema, bahasa Inggris/Indonesia | settings | 🟨 |

### Implementasi dan selisih di Fase 1 dan 2

Status 🟨 menandai fitur yang masih punya selisih atau belum menyelesaikan validasi. Tes terisolasi mencakup beberapa alur, dan sidebar Timeline sudah dibuka lewat Ctrl+3 di jendela native.

- Bahasa Indonesia: Settings → General → Language menerapkan kamus RaKit pada UI Terminal yang sudah dipindahkan. Teks tanpa entri terjemahan memakai bahasa Inggris. Pemeriksaan visual tiap layar masih terbuka.
- Quake: Off, Slide, Fade, dan Genie berlaku saat buka dan tutup. Reduce Motion mematikan transisi. Quake masih memakai jendela utama. Selama Quake tampil, tombol window disembunyikan dan jendela utama menjadi panel non-activating (`GPUIPanel`) supaya tetap di atas Space lain dan app fullscreen. Quake menutup sendiri saat fokus pindah ke app lain. Fokus panel, IME, fullscreen Space, dan multi-monitor menunggu verifikasi di jendela macOS.
- Terminal Background: motif statis seperti RaKit lama.
- Jendela: ukuran minimum 640 × 420 pt mengikuti RaKit lama. Ukuran, posisi, dan layar jendela normal dipulihkan dari profil aktif saat restart.
- History menggabungkan riwayat RaKit dan ekor `HISTFILE` lokal di memori. Ctrl+R memakai pencarian fuzzy dan menampilkan direktori, durasi, serta exit code jika tersedia.
- Block: daftar virtual memakai tinggi baris yang mengikuti jarak pembatas dan header RaKit. Command Timeline ada di sidebar Explorer dengan pencarian, filter status, dan lompatan ke blok. Seleksi dan penyalinan teks dibatasi ke pane asal, sesuai panduan Terminal lama.
- Find: menghitung dan menavigasi hasil dari grid command yang sedang berjalan.
- Settings: Customize mengubah nama, warna tema, dan 16 warna ANSI di slot Light/Dark dengan preview sebelum Apply. Option as Meta memakai sisi tombol dari event AppKit. Kedua jalur masih perlu diuji di jendela native. Contoh input Shell (PS1) memuat teks prompt dari PTY Zsh terpisah dengan waktu tunggu terbatas. General → Appearance memuat UI font size 90–120% dengan key `general.uiFontScale` dari RaKit lama. Composer dan grid tetap memakai ukuran font Terminal. Penulisan pengaturan tersedia di profil terisolasi. Menu bar/Dock, font Notes, dan Network Tools mengikuti fase masing-masing.

- Warna tema komunitas mengikuti RaKit lama (D26). Peran warna ke-98 tema cocok dengan keluaran `themes.ts` pada 25 Desember 2026. Rupa jendela utama belum dibandingkan berdampingan.
- Git memakai toolbar ringkas dari RaKit lama. History memiliki pilihan kolom pencarian dalam satu dropdown; Pull Requests memakai dropdown status dan tampilan penuh saat daftar kosong. Changes memakai tampilan pohon secara default dan file baru tampil dengan nomor baris. Tab dapat diganti dengan tombol panah saat bilah tab fokus. Daftar commit di History, Branches, dan Stashes meminta halaman berikutnya saat digulir mendekati akhir. Daftar commit dan branch mendukung multi-select dan navigasi keyboard. Aksi Rebase Onto, Squash/Fixup, dan Compare sudah tersambung ke backend Git. Menu commit bisa menyalin info Git lengkap dan menyimpan patch. Aksi mutasi menangkap HEAD dan ref sebelum meminta konfirmasi atau membuka form. Aksi commit memakai dialog terpusat dengan konteks branch, hash, dan dampak operasi. Squash dan Edit Commit Message memakai editor multiline yang mempertahankan draf jika operasi gagal. Stash and continue menerima pesan opsional dan menawarkan terapkan ulang secara default.
- Command Palette: fallback fuzzy memakai skor Skim. Grup SSH menampilkan host tersimpan beserta endpoint dan mendukung koneksi serta Recent. Profil terisolasi juga menyediakan aksi New SSH host. Grup Notes dan Database menunggu porting fitur masing-masing.
- Output block: baris logis panjang mengikuti lebar pane hingga batas retensi blok. Find menuju baris visual yang memuat hasil. Command yang sedang berjalan memakai grid terminal. Tautan HTTP(S) teks dan OSC 8 dapat dibuka dari klik atau menu konteks.
- Composer: shortcut Ctrl+R dan Ctrl+Space mengikuti override. Option+. mengambil argumen terakhir saat Option as Meta aktif. Smart Select berlaku di composer dan output blok. Home/End menuju batas draft. Shift+End, Cmd+Shift+→, Ctrl+E, Cmd+Backspace, dan Cmd+Delete memakai batas baris logis sesuai RaKit lama. Ctrl+U dan Ctrl+K memotong baris logis untuk Ctrl+Y. Saran inline tampil di semua baris dan membungkus dari kiri; composer ikut membesar. Lebar bungkus dan saran yang tampil dari riwayat SSH belum diuji langsung. Composer menyusut dan naik kembali saat command berjalan dan selesai.
- Explorer: Enter membuka preview file yang dipilih dari hasil ⌘F. Drop dari Finder ke folder menyalin file ke situ sebagai tambahan native.
- Completion: heredoc menahan completion pada delimiter dan isi. Command substitution, backtick, dan process substitution memakai konteks perintah terdalam. Host untuk `ssh` diambil dari profil tersimpan, `~/.ssh/config` dan `known_hosts` di Mac ini. Di composer SSH, target Makefile dan alias Git dibaca dari server.
- Preview file: mode Source memakai lipatan dari parser editor dan shortcut Cmd+Option+[ / Cmd+Option+]. Preview gambar lokal dan SSH menampilkan dimensi piksel, Fit, dan 100%, termasuk format BMP dan ICO. Warna sintaks mengikuti tema RaKit. Markdown memakai RaTeX dengan font KaTeX dan perender Mermaid native. Tata letak dan cakupan sintaks kedua perender perlu dibandingkan dengan RaKit lama.
- Shell lokal: setelah shell yang sudah siap keluar, pane yang sama memulai PTY baru setelah cleanup. Draft dan blok tetap berada di pane. Output command tanpa prompt akhir disimpan di memori dengan status Unknown.
- Notifikasi: command panjang dan event Codex memakai notifikasi sistem GPUI. Event Codex dari tab lain memberi badge serta toast saat jendela aktif. Settings → Terminal → Notifications menyediakan salin konfigurasi relay untuk SSH.
- Tab: tab bisa difokus dan diurutkan melalui keyboard. Saat drag, pratinjau seukuran tab mengikuti pointer, target diberi garis, dan strip menggulir di tepinya. Escape membatalkan drag. Preview dan draft melekat pada pane. Menutup pane, tab, jendela, atau aplikasi meminta konfirmasi jika ada draft file.

### Validasi fase 1 dan 2 (26 Desember 2026)

`cargo test --workspace --locked`: 460 lulus. Alur utama tiap baris Fase 1 dan 2 (kecuali Quake, notifikasi, dan agent) sudah dijalankan di jendela native dengan profil terisolasi. Semua baris tetap 🟨 karena masing-masing masih punya bagian yang belum diverifikasi.

Belum diverifikasi di jendela:

- IME (termasuk CJK) dan Option as Meta.
- Quake, notifikasi, dan alur agent.
- Restart shell setelah `exit`, batas scrollback dan reflow, batas 16 pane, buka tautan, Smart Select, override `keybindings.json`.
- Font, ukuran, kursor, opacity, blur, foto latar, impor/ekspor tema, ligatur, thin strokes.
- Completion path/variabel/alias, prefix ↑, bookmark, New file, preview gambar, Stashes dan sebagian aksi Git, edit/hapus Saved Command, Recent di Palette.

Selisih yang diketahui dari RaKit lama:

- Keypad application mode tidak didukung. Paste membuang karakter ESC di dalam isi bracketed paste.
- Batas draft 64 KiB diperiksa saat tempel dan submit, bukan saat mengetik.
- cwd pane tidak dipulihkan saat restart, sama dengan format layout lama. Layout yang gagal dimuat hanya memberi pemberitahuan.
- Command berawalan spasi tidak pernah disimpan ke history. Find dan filter memakai regex Rust.
- Delete lokal memeriksa identitas file tepat sebelum memanggil `/usr/bin/trash`, tanpa folder staging.
- Palette tidak punya Retry. Recent untuk catatan memakai path atau judul.
- Quake memakai jendela utama. Notifikasi tidak memakai suara khusus. Blur hanya aktif/nonaktif.
- Command agent tambahan hanya dikenali di sesi lokal.
- "lines", "Version", dan placeholder pencarian Settings belum ikut bahasa yang dipilih.

## Fase 3: SSH

| Fitur | Acuan | Status |
| --- | --- | --- |
| Vault host, Keychain, askpass, urutan host | ssh/README | 🟨 |
| Terminal SSH, integrasi Bash/Zsh, SSH manual, reconnect | ssh/README | 🟨 |
| History, completion, Explorer, Git, dan lampiran gambar lewat SSH | ssh/README, terminal/README | 🟨 |
| Port forwarding loopback | ssh/README | 🟨 |
| SFTP dua panel, antrean, remote ke remote | ssh/sftp | 🟨 |

- Vault SSH dibuka lewat ⌥3, menu workspace, atau Command Palette. Tab Host memiliki pencarian termasuk port eksplisit, urutan kartu dengan drag atau Alt+↑/↓, serta draft dan konfirmasi Remove yang bertahan saat halaman ditutup. Fokus kembali ke kontrol terakhir yang masih tersedia. "Buka di SSH" dari Network Tools mengisi pencarian bila alamat sudah tersimpan. Tes profil terisolasi meliputi tambah, edit, hapus, urutan SQLite dan rollback credential dengan Keychain tiruan. Askpass memakai namespace native. Kredensial lama tetap memakai prompt interaktif. Layout campuran lokal dan SSH dipulihkan bersama tab dan split-nya.
- Port Forwarding memuat daftar tunnel, New/Edit, Start/Stop, urutan, dan konfirmasi Remove. Escape menutup dropdown host dan mempertahankan draft tunnel. Polling berhenti saat tampilan tersembunyi, sementara tunnel tetap aktif. Uji loopback melewatkan HTTP melalui tunnel dan memeriksa bahwa listener dilepas setelah Stop dan penutupan backend.
- SFTP memuat dua panel, operasi file, drag antar-panel, menu konteks AppKit, peran tabel untuk aksesibilitas, tooltip shortcut, preview, dan antrean serial. Uji loopback mencakup upload, download, konfirmasi overwrite dan relay melalui dua koneksi SSH. Tes SFTP lokal juga mencakup pembatalan, operasi file, dan isolasi token panel. Jika jalur transfer terputus, worker menutup koneksi transfer dan mencoba menghapus file `.part` milik job lewat koneksi baru ke tujuan. Jika tujuan masih tidak tersedia, penghapusan dicoba lagi saat tujuan tersambung selama aplikasi masih berjalan. Uji loopback memastikan pembatalan menghapus file parsial, termasuk saat koneksi cleanup pertama gagal dan tujuan baru tersambung kemudian. Antrean cleanup tersimpan di memori.
- Quit dari aplikasi membatalkan transfer dan koneksi SFTP yang sedang dibuka, menghentikan tunnel, serta menunggu worker Terminal sebelum memanggil Quit GPUI. Hook GPUI tetap menjadi jalur cadangan saat aplikasi keluar lewat jalur lain.
- SSH manual dari Terminal mendukung `ssh host` dan opsi interaktif yang dikenali. Autentikasi dan banner masuk lewat PTY. Setelah prompt Zsh atau Bash 4.4+ siap, composer dan command blocks kembali tersedia di pane yang sama. `exit` atau login gagal mengembalikan prompt lokal. Remote command, tunnel, multiplexing kustom, dan `command ssh` tetap mengikuti OpenSSH biasa.
- Composer SSH menolak baris Bash di atas 1.023 byte dan mempertahankan draft. Input Zsh panjang, multiline, atau bertab dikirim setelah widget Zsh menyatakan siap. Composer membersihkan draft setelah shell mengonfirmasi penerimaan dan ZLE menutup editor. Timeout, pembatalan, dan perubahan koneksi mempertahankan draft. Uji loopback mencakup draft 60 KiB dengan Unicode, tab, dan baris yang diawali `~.`.
- Layar koneksi SSH menampilkan tahap yang diamati dan waktu berjalan. SSH manual dapat melaporkan pemeriksaan konfigurasi, pembukaan koneksi, dan startup shell remote. Tab dari vault melaporkan persiapan PTY dan pembukaan koneksi. Saat output autentikasi atau banner tiba, area terminal langsung terlihat dan tetap menerima input.
- SSH manual dan host tersimpan memakai integrasi Zsh atau Bash 4.4+ dan channel privat dari koneksi pane. Di composer SSH, riwayat RaKit di SQLite dibedakan menurut shell, pengguna, dan host yang dilaporkan sesi terintegrasi. Ekor file history shell di server ditambahkan ke memori. Completion membaca katalog shell, path dan ref Git remote.
- Explorer menampilkan pohon, penanda status Git dan preview teks. Seret file atau folder ke terminal sesi asal untuk menyisipkan path ber-quote. Pencarian nama dan isi (perlu ripgrep di server), penyuntingan dan simpan, aksi file, serta preview gambar sampai 8 MB tersedia. Uji loopback membaca Explorer dan Git setelah membuka ulang sesi tersimpan dan melalui SSH manual. Lampiran agent dikompres lalu diunggah lewat subsystem SFTP pada koneksi pane. Batas input 16 MiB per batch masih dihitung sebelum kompresi.
- Git membuka Changes, History, Branches, Stashes dan Pull Requests untuk repo remote. Changes mendukung diff, preview file baru, stage/unstage, discard dan commit. Aksi branch, commit dan stash yang ada di UI native memakai helper Git melalui koneksi pane. Helper mutasi memerlukan Bash di server. Pull Requests memakai GitHub CLI lokal seperti RaKit lama.

Rangkaian verifikasi otomatis meluluskan 276 tes library di `rakit-core`, `rakit-ssh`, dan `rakit-terminal`. Uji integrasi memakai profil sementara dan server OpenSSH loopback dengan kunci fixture. Konfigurasi klien fixture diteruskan melalui `ssh -F` di salinan build pengujian. Tes GPUI headless meliputi ⌥3, navigasi tab SSH dengan tombol panah, Escape, buka ulang, dan Quit. Interaksi AppKit, VoiceOver, dan gesture drag di jendela native masih menunggu validasi. Keychain asli, password login, MFA, ProxyJump dan koneksi di luar loopback juga belum diuji. Status 🟨 mengikuti batas verifikasi tersebut.

## Fase 4: Network Tools, System Monitor, menu bar

| Fitur | Acuan | Status |
| --- | --- | --- |
| Ping dan riwayat insiden | network-tools/ping-history | 🟨 |
| Traceroute, Port Scan, IP Scanner, Local Ports | network-tools/ | 🟨 |
| System Monitor: metrik, pohon proses, aksi proses | system-monitor | 🟨 |
| Menu bar: popup, latency, network speed | settings | 🟨 |

Network Tools dibuka lewat menu aplikasi, Command Palette, atau `⌥1`. Kelima alat sudah dipindahkan beserta kirim host antar-alat, dari dan ke halaman SSH, riwayat host bersama di SQLite, serta Settings → Network Tools. Menulis host, riwayat, dan pengaturan hanya berjalan di profil terisolasi. Tes crate `rakit-network` lulus; belum diverifikasi di jendela native maupun jaringan LAN nyata (notifikasi Ping, izin Local Network, dan nama Bonjour memerlukan bundle `.app`). Selisih dari RaKit lama: resume Ping saat startup hanya berlaku bila `ping.resumeOnStartup` tersimpan eksplisit dan profil bisa ditulis. Kelima tab memakai navigasi segmented, field bersama dan tabel tanpa garis antarbaris. Ping menampilkan aksi Tambah host berlabel serta kontrol mulai dan berhenti yang ringkas.

System Monitor dibuka lewat menu workspace, Command Palette, atau `⌥5`. Dashboard native memakai kolektor macOS dari RaKit lama untuk delapan kartu KPI, pohon proses, dan detail PID. Urutan kartu, lebar, dan visibilitas memakai tabel SQLite yang sama. Tes dengan profil terisolasi memeriksa layout lama yang masih memuat kolom GPU, pembacaan metrik, detail PID, dan penghentian child uji. Pemeriksaan visual berdampingan masih menunggu tahap validasi.

Settings → General → Menu Bar memakai key `systray` RaKit lama. Klik kiri membuka popup System Monitor di bawah item. Klik kanan menampilkan Open RaKit dan Exit. Latensi mengambil hasil dari Ping yang sudah berjalan. Kecepatan menjumlahkan unduh dan unggah dari adaptor `en*`. Popup membaca CPU, GPU, RAM, jaringan, dan latensi saat terbuka, dengan grafik delapan sampel dan bagian yang bisa dibuka sesuai preferensi. Ping, SSH, dan Notes bisa dibuka langsung dari bagian masing-masing. Database menampilkan ringkasan profil lama. Membuka workspace Database menunggu porting fase 6. Popup sudah dibandingkan berdampingan dengan RaKit lama yang terpasang (tema gelap Aura, bahasa Inggris, profil terisolasi): tampilan tertutup, Top Processes terbuka, popover CPU dan RAM, menu klik kanan, serta buka dan tutup lewat klik. Popup dan jendela utama memakai turunan warna yang sama (D26). Tema terang, bahasa Indonesia, bagian Ping, SSH, Notes, dan Database dalam keadaan terbuka, VoiceOver, serta beberapa layar belum dibandingkan.

## Fase 5: Notes

| Fitur | Acuan | Status |
| --- | --- | --- |
| Explorer folder, CRUD, trash, impor, search | notes | 🟨 |
| Editor Source, autosave, konflik disk | notes | 🟨 |
| Live Preview termasuk edit tabel di tempat | notes | 🟨 |
| Reading view: GFM, HTML terfilter, sorotan kode, KaTeX, Mermaid | notes | 🟨 |

Notes dibuka lewat `⌥2`, menu aplikasi, atau Command Palette, dan memakai folder `notes/` yang sama dengan RaKit lama. AI Catatan sudah ada; AI SQL belum. Tes penyimpanan dari RaKit lama dan tes render tanpa jendela mencakup penyuntingan, autosave, tabel serta fokus Explorer setelah pencarian. Uji jendela macOS dengan profil terisolasi mencakup urutan menu workspace, Live Preview, Source, Reading view, menu klik kanan macOS di editor, checklist, penyuntingan sel dan keluar dari mode edit sel, drag antarfolder, serta Quit dan buka ulang setelah edit.

Selisih dari RaKit lama:

- HTML terfilter diproses di Reading view dan Live Preview. Tampilan tag format mengikuti perender native, misalnya `kbd` tampil dengan gaya kode.
- Explorer menggulung selama drag di tepi daftar. Pembatalan drag dan gulir ketika pointer diam di tepi masih perlu diuji di jendela native.
- Komposisi IME, batas ukuran, dan undo tercakup dalam tes editor. Input melalui metode CJK macOS dan AI dengan provider aktif masih perlu diuji di jendela native.
- Popup menu bar menampilkan folder dan jumlah catatan langsung tanpa membaca isi Markdown.

## Fase 6: Database

Wizard Add Database Connection hanya menampilkan SQLite dan PostgreSQL.


| Fitur | Acuan | Status |
| --- | --- | --- |
| Vault koneksi, impor URL, katalog, struktur, diagram | database | 🟨 |
| Editor SQL: highlight, completion, format, snippet, file query | database | 🟨 |
| Grid data: virtual, edit, tambah, hapus, ekspor | database | 🟨 |
| SQLite, PostgreSQL, MySQL/MariaDB | database | 🟨 |
| Turunan SQL: CockroachDB, TiDB, YugabyteDB, TimescaleDB, Redshift | database | 🟨 |
| MSSQL, Oracle, Db2, Firebird, ClickHouse, BigQuery | database | 🟨 |
| MongoDB, Redis/Valkey, Cassandra/ScyllaDB, Elasticsearch/OpenSearch, Neo4j, InfluxDB, Qdrant, Chroma | database | 🟨 |

Database dibuka lewat `⌥4`, menu workspace, atau Command Palette. Lingkup porting aktif dibatasi ke SQLite dan PostgreSQL. Workspace menampung hingga 12 tab dan menggulir deret tab agar tab yang baru diaktifkan terlihat. Pada deret tab, panah kiri dan kanan memindahkan fokus dan tab aktif. Home dan End membuka tab terluar, sementara Option dan panah menggeser urutan tab. Shift+F10 membuka menu tab yang terfokus. Tab dengan kueri aktif harus selesai atau dihentikan sebelum bisa ditutup. Close All dan Close Others menunggu penyimpanan file SQL yang berubah dan meminta konfirmasi untuk membuang perubahan jika draf belum tersimpan. Setelah penutupan, fokus kembali ke tab aktif, tombol New query, atau explorer. Catatan konektor lain di bawah merekam pekerjaan yang sudah ada untuk tahap berikutnya. Klik nomor baris pada grid SQLite atau PostgreSQL untuk membuka detail dengan nilai yang dapat diseleksi dan disalin. Di grid, ⌘C menyalin seleksi teks jika ada, atau seluruh nilai sel yang terfokus.

Migrasi SQLite awal Native identik dengan migrasi RaKit lama, termasuk tabel profil, snippet, dan target file SQL. Keduanya memakai application ID `0x52614b74` dan versi skema `1`. Pemeriksaan ini membandingkan skema di repositori. Verifikasi pulang-pergi pada profil pengguna dan perbandingan UI berdampingan tetap terbuka.

- Vault SQLite menyediakan wizard tiga langkah, tes koneksi, pindah path, ganti nama, dan hapus profil. Locate File menunggu kueri selesai sebelum mengganti path. Save & Open memakai ulang profil dengan path kanonik yang sama, termasuk profil lama yang mencatat path hanya di JSON target. Katalog bisa dibuka dari Command Palette. Explorer menyediakan filter, grup objek, menu konteks, dan navigasi keyboard. Shortcut Find mencari SQL saat editor fokus dan membuka filter objek di luar editor. Collapse all menutup filter objek, sementara Close all tersedia setelah kueri selesai. Pembatas Explorer mendukung panah, Home/End, dan reset dengan klik ganda. Tab mendukung seret untuk mengubah urutan. Tombol tambah membuka editor untuk profil SQL yang tersimpan, termasuk PostgreSQL yang belum tersambung. Nomor tab Query dihitung terpisah dari tab tabel dan diagram. Menutup koneksi menutup tampilan tabel dan diagram sambil mempertahankan draf di tab SQL hingga koneksi dipilih kembali. File SQL yang sudah dibuka tetap dapat disimpan ke lokasi asalnya. Menghapus profil menutup file SQL miliknya setelah penghapusan berhasil dan menunggu draf file tersimpan sebelum melanjutkan.
- Aksi edit grid dan skema disembunyikan pada profil yang membuka database internal RaKit, termasuk lewat alias file yang terdeteksi saat katalog dimuat. Grid mempertahankan halaman terakhir saat memuat ulang dan menahan perubahan baris serta paginasi sampai halaman baru siap. Grid memuat halaman dengan sort dan filter kolom, pilihan baris, detail dan edit sel, tambah, ubah, duplikat dan hapus baris. Form baris memfokuskan kolom wajib pertama dan kembali ke field pertama yang masih kosong saat validasi gagal. Grid mendukung salin atau ekspor CSV/TSV/JSON/Markdown. JSON memakai daftar kolom dan baris jika label kolom duplikat agar setiap nilai tetap tersedia. Tanpa seleksi atau pencarian halaman, ekspor hasil kueri lokal mencakup semua baris yang dimuat setelah sort dan filter. Jika halaman SQLite di luar halaman pertama kosong setelah dimuat ulang, grid kembali ke halaman pertama dengan sort dan filter yang sama. Pilihan jumlah baris memakai dropdown dengan nilai aktif dan dapat dioperasikan lewat keyboard. Navigasi keyboard menggulir hingga sel aktif terlihat. Escape atau klik area kosong melepas fokus sel, panah bawah kembali ke sel pertama, dan menahan Space tidak berulang kali mengubah pilihan baris. Nomor baris tetap di kiri saat menggulir horizontal dan nilai sel tersedia di tooltip. `SELECT` langsung dengan kolom yang bisa dilacak ke satu tabel memakai paginasi SQLite. Kueri yang lebih kompleks menghasilkan grid hanya-baca dengan sort dan filter di memori. Sort numerik mempertahankan presisi desimal jika semua nilai non-NULL pada kolom adalah angka. Reload mempertahankan kontrol grid ketika kolom hasil tetap sama. Header hasil SQL SQLite menampilkan tipe deklarasi dan constraint kolom asal bila tersedia, termasuk pada hasil kosong.
- Formulir baris SQLite dan PostgreSQL memeriksa batas 16.384 unit UTF-16 pada nilai yang diubah sebelum mengirimnya ke database. Jika melebihi batas, formulir mempertahankan nilai dan memfokuskan kolom terkait.
- Editor SQL menyediakan Run/Stop, eksekusi seleksi atau statement di kursor (ruang dan komentar antarstatement memilih statement sebelumnya), completion kata kunci dan nama objek SQLite serta template bawaan dengan placeholder tertaut (Tab dan Shift+Tab), Format SQL (⌘⌥F), cari dan ganti teks di editor, komentar baris (⌘/), hapus baris (⌘⇧K), pindah dan duplikat baris (⌥↑/↓ dan ⌥⇧↑/↓), alih fungsi Tab antara indentasi dan navigasi fokus (⌃⇧M), penghapusan ke batas baris SQL dengan ⌘Delete atau Fn+⌘Delete, konfirmasi perubahan data, dan pembatas tinggi yang bisa diatur lewat keyboard atau dikembalikan ke ukuran otomatis dengan klik ganda. Shortcut Run mengabaikan pengulangan dalam 300 ms untuk draf dan seleksi yang sama. Menjalankan SELECT bawaan dari tab Data menghapus sort dan filter kustom SQLite maupun PostgreSQL. Tab kueri menyimpan draf dan hasil per koneksi selama tab terbuka. Tab file SQL tetap memakai isi dokumen yang sama saat target berganti. Aksi Open in SQL editor dari tabel membuka dan menyeleksi contoh SELECT tanpa menjalankannya. Tab Data menyediakan editor di atas grid. Tab Properties menampilkan DDL, kolom, foreign key, indeks, dan trigger. DDL SQLite dan kueri view PostgreSQL dapat diseleksi dan menampilkan penanda jika dipotong pada 32.768 karakter. Tempel lewat pintasan editor dibatasi hingga 64 KiB, dengan memperhitungkan teks yang diganti.
- SQLite mendukung create table/view serta perubahan skema melalui preview dan konfirmasi. Diagram ER tersedia untuk koneksi dan tabel. File kueri dan snippet menggunakan penyimpanan RaKit lama. SQL AI dapat menyusun atau menjelaskan kueri dengan metadata skema yang dipilih pengguna.
- Uji jendela macOS dengan profil terisolasi mencakup membuka wizard, memilih profil lewat Command Palette, membuka katalog dan grid, pindah ke baris 101–125, mengubah ukuran halaman ke 25 baris, membuka Properties dan diagram ER, serta mengisi template selg dengan Tab dan menjalankan hasilnya. Footer dengan dropdown ringkas diverifikasi pada jendela uji standar. Dialog pemilih file diperiksa lewat simulasi GPUI untuk alur simpan, karena otomasi macOS tidak dapat mengonfirmasi pilihan file pada uji jendela.
- Format SQL sudah dicocokkan dengan keluaran RaKit lama pada contoh SELECT dengan IN dan LIMIT/OFFSET, CTE rekursif dan bertingkat, serta PRAGMA. Editor mempertahankan draf bila formatter mengubah token SQL. Paritas formatter masih terbatas pada contoh yang diuji. Dropdown jumlah baris dan popup completion memakai komponen GPUI. Perbandingan visual berdampingan dengan RaKit lama masih diperlukan. Profil konektor yang belum dipindahkan tampil sebagai Unavailable.

Port PostgreSQL mencakup wizard, explorer, grid, editor SQL, Properties, dan diagram ER. Pustaka SQL snippets memilih dialek sesuai koneksi dan membaca snippet SQLite maupun PostgreSQL dari penyimpanan RaKit lama. Editor dapat menyimpan dan membuka file SQL dari cabang Query serta mengganti target file antara profil SQLite dan PostgreSQL. Profil tersimpan dengan target valid dapat tampil di Command Palette dan membuka katalog tabel serta view per skema melalui TLS. Prompt koneksi menerima kata sandi sementara atau nilai kosong. Jika kata sandi sesi dihapus setelah kegagalan autentikasi, membuka profil lagi dari Explorer atau Command Palette meminta kata sandi baru. Kegagalan koneksi ditampilkan di prompt yang sama agar kata sandi dapat diisi ulang. Kata sandi sementara baru dapat dipakai ulang setelah server berhasil membuka katalog untuk target yang sama dengan profil tersimpan. Kredensial berada di memori selama koneksi terbuka dan tidak memakai Keychain RaKit lama. Wizard dapat menyiapkan profil PostgreSQL baru dari isian manual atau URL, menjalankan pemeriksaan koneksi, lalu menyimpan profil dengan opsi membuka koneksi. Skema dapat diciutkan dari pohon. Tiap skema mempunyai grup Tables dan Views dengan jumlah objek, filter terpisah, dan aksi muat ulang. Tombol tambah pada grup membuka form pembuatan tabel atau view PostgreSQL di skema tersebut. Form tabel mendukung primary key komposit dan form view menerima satu kueri. Properties menyediakan ganti nama tabel serta tambah, ganti nama, dan hapus kolom, dengan preview SQL dan pemeriksaan ulang versi tabel sebelum Apply. Properties juga mendukung komentar tabel dan kolom serta perubahan tipe, default, dan NOT NULL kolom. Indeks kolom biasa dan trigger per baris dapat ditambahkan, diganti, dan dihapus melalui preview dan transaksi yang sama. Form trigger merujuk fungsi trigger PostgreSQL yang sudah ada. Form foreign key mendukung tambah, ganti, dan hapus constraint, termasuk kolom komposit serta rujukan lintas skema. Cabang tabel dan view menampilkan kolom, indeks, dan trigger, serta menyediakan akses ke Data, Properties, dan editor SQL. Nama koneksi dapat diubah dari menu profil. Profil yang tidak merujuk ke kredensial lama juga dapat diubah alamat, database, pengguna, dan pengaturan TLS-nya, atau dihapus. Perubahan pengaturan memutus koneksi aktif sebelum memakai target baru. Properties menampilkan komentar tabel dan kolom, foreign key, indeks, trigger, serta definisi view. Diagram ER dapat dibuka per koneksi atau per tabel dan memuat foreign key lintas skema, termasuk key komposit. Grid mendukung filter, sort, salin, dan ekspor. Sel dan baris dengan nilai skalar yang didukung dapat diedit pada tabel reguler dengan primary key yang didukung. Grid juga menyediakan tambah, duplikat, dan hapus baris sesuai izin koneksi. Aksi yang dapat memicu efek samping lewat trigger, rule, atau cascade dibatasi saat grid dimuat dan diperiksa kembali sebelum perubahan dijalankan. Perubahan grid memeriksa ulang versi skema. Edit, duplikat, dan hapus juga memeriksa versi tuple dan nilai primary key untuk menolak baris yang berubah. Hapus beberapa baris berlaku dalam satu transaksi. Paginasi tersedia untuk tabel dengan primary key yang seluruh kolomnya dapat dibaca dalam batas pratinjau. Preview tabel PostgreSQL memakai batas tampilan 512 KiB tanpa mengurangi jumlah baris per halaman. Baris dengan nilai yang dipotong untuk memenuhi batas menjadi hanya-baca. Preview tabel PostgreSQL menampilkan jumlah halaman saat hitung total selesai dalam 300 ms dan kembali ke awal jika halaman saat ini kosong setelah dimuat ulang. AI SQL memakai dialek PostgreSQL dan metadata kolom dari skema yang dipilih pengguna. Format SQL tersedia di PostgreSQL dan mempertahankan draf jika token berubah. Autocomplete editor PostgreSQL menawarkan skema, tabel, dan kolom pada koneksi aktif, termasuk lewat alias tabel pada klausa level atas. Saran mengikuti skema aktif, dan nama tabel tanpa skema diselesaikan mengikuti search path PostgreSQL. Saran tabel di skema lain memakai nama berkualifikasi. Pemilihan pernyataan dan autocomplete PostgreSQL memperlakukan literal dollar-quoted dan komentar bertingkat sebagai satu token. Metadata autocomplete menyimpan sampai 24 tabel dan dibuang saat katalog koneksi dimuat ulang. Editor SQL PostgreSQL menjalankan pernyataan baca dari posisi kursor atau seleksi, menampilkan hasil di grid, dan mendukung batal serta jalankan ulang. Cancel pada kueri baca mengirim permintaan pembatalan PostgreSQL ke sesi yang menjalankan kueri. Editor juga menjalankan satu INSERT, UPDATE, atau DELETE tanpa RETURNING setelah konfirmasi, lalu menampilkan jumlah baris terdampak. Jika server belum mengonfirmasi hasil commit, editor meminta pengguna memuat ulang data sebelum mencoba lagi. Hasil SELECT langsung dari satu tabel, termasuk alias kolom, mendukung edit, hapus, dan duplikat saat seluruh primary key yang didukung ikut dipilih dan akun punya izin terkait. Duplikasi menyalin nilai kolom yang tidak ditampilkan langsung dari baris sumber. Header hasil SQL PostgreSQL menampilkan tipe keluaran dan constraint kolom asal bila tersedia, termasuk pada hasil kosong. Hasil SELECT langsung dari tabel biasa dengan primary key lengkap memakai paginasi, sort, dan filter di server, termasuk untuk akun yang hanya bisa membaca. Penghitungan total dibatasi 300 ms agar tombol pindah halaman tetap tersedia saat total belum diketahui. ORDER BY dapat memakai alias atau kolom sumber yang tidak ditampilkan. Di tab Data, LIMIT menentukan ukuran halaman dan OFFSET menentukan awal halaman. Pager memperbarui pernyataan yang masih ada di editor. Di tab Query, LIMIT dan OFFSET membatasi hasil yang ditelusuri. Kata sandi di memori selama koneksi terbuka mengikuti D28. Validasi server PostgreSQL masih terbuka.

CockroachDB, YugabyteDB, dan TimescaleDB mulai memakai wizard server, katalog, pratinjau, dan editor SQL bersama. Jenis profil dan port bawaan mengikuti konektor masing-masing. Koneksi memeriksa versi CockroachDB dan YugabyteDB atau keberadaan ekstensi TimescaleDB. Edit grid, detail objek khusus tiap produk, dan validasi server belum selesai. Amazon Redshift memakai TLS wajib, katalog SVV, pratinjau berpaginasi, Properties kolom, dan editor SQL. Eksekusi perubahan SQL memerlukan konfirmasi. Validasi terhadap klaster Redshift masih terbuka.

MySQL, MariaDB, dan TiDB mulai dipindahkan. Wizard menerima URL satu host dan mewajibkan TLS dengan verifikasi sertifikat serta hostname. Profil memakai struktur data RaKit lama. Adapter membuka katalog, pratinjau dengan filter dan sort, paginasi, serta metadata kolom. Editor SQL menjalankan SELECT dan satu INSERT, UPDATE, atau DELETE setelah konfirmasi. Hasil tampil di grid. Properties menampilkan definisi tabel atau view, foreign key, indeks, dan trigger sesuai metadata yang diberikan server. Perubahan grid dan validasi terhadap server masih terbuka.

Redis dan Valkey mulai dipindahkan. Wizard menerima URL langsung atau TLS, nomor database, pengguna ACL opsional, dan kata sandi sementara. Tab Keys mendukung pola glob serta navigasi SCAN maju dan mundur. Pemilihan key menampilkan tipe, TTL, dan cuplikan nilai untuk string, list, hash, set, sorted set, dan stream. Browser dapat membuat key string dengan TTL opsional, menyunting string UTF-8 dalam batas editor sambil mempertahankan TTL, serta menghapus key setelah konfirmasi. Edit dan hapus memakai revision dari snapshot atomik. Browser juga dapat memasang atau menghapus TTL dan menambah atau menghapus entri stream dari snapshot. List, hash, set, sorted set, dan stream dapat dibuat dari input JSON. List, hash, set, dan sorted set UTF-8 yang masuk batas snapshot dapat diganti sambil mempertahankan TTL key serta TTL field hash yang dipertahankan. Penyuntingan data biner, form per baris, penyimpanan kredensial, dan validasi server masih terbuka.

ClickHouse mulai dipindahkan lewat HTTP(S). Wizard menerima URL serta CA PEM, katalog menampilkan tabel dan view, dan Properties menampilkan metadata kolom serta definisi objek. Grid baca mendukung filter, sort, dan paginasi. Editor menjalankan kueri baca dengan mode server readonly. Editor mendukung INSERT, UPDATE, dan DELETE setelah konfirmasi. Hasil perubahan yang belum dikonfirmasi server ditampilkan sebagai belum pasti. Edit grid dan validasi terhadap server masih terbuka.

Elasticsearch dan OpenSearch mulai dipindahkan. Wizard memakai HTTPS terverifikasi, API key untuk Elasticsearch, serta username dan password untuk OpenSearch. OpenSearch mendukung pola indeks opsional. Katalog menampilkan indeks konkret yang terbuka, grid menampilkan cuplikan dokumen, dan Properties menampilkan mapping. Editor Query DSL menerima satu klausa JSON untuk indeks aktif. Paginasi dan muat ulang memakai klausa terakhir yang dijalankan. Dokumen bisa dibuat dengan ID dan routing opsional, diganti dari JSON, atau dihapus setelah konfirmasi. Penggantian dan penghapusan memeriksa UUID indeks, sequence number, primary term, dan routing dari hasil pencarian. Aksi tulis membutuhkan akses metadata UUID dan izin tulis server. Validasi terhadap server masih terbuka.

MongoDB mulai dipindahkan. Wizard mendukung satu host atau URL SRV, database autentikasi, dan TLS sesuai profil. Katalog menampilkan koleksi serta view dan dapat dibuka untuk membaca Extended JSON kanonik dengan 20 dokumen per halaman. Filter Extended JSON dan sort field berlaku saat berpindah halaman. Klik ganda dokumen untuk membaca Extended JSON lengkap dalam batas ukuran; fingerprint memastikan dokumen yang dibuka masih sama dengan hasil pratinjau. Koleksi biasa mendukung tambah, ganti, dan hapus dokumen dengan Extended JSON. Penggantian dan penghapusan memeriksa UUID koleksi serta isi dan tipe BSON sebelum menulis. View, koleksi capped, dan time-series tetap baca-saja. Validasi terhadap server masih terbuka.

## Fase 7: AI dan cutover

| Fitur | Acuan | Status |
| --- | --- | --- |
| Provider OpenAI-compatible dan Codex CLI | settings | 🟨 |
| Tanya AI, Jelaskan error, saran command | terminal/README | 🟨 |
| AI Catatan dan AI SQL | notes, database | 🟨 |
| Impor data, bundle, penandatanganan, pengganti RaKit | [data](data.md) | ⬜ |

Bundle macOS untuk dev dan rilis memakai aset `src-tauri/icons/icon.icns` dari RaKit lama untuk ikon Dock dan Finder.

Terminal AI mendukung OpenAI-compatible API dan Codex CLI di Settings → AI. API key ditangani oleh Keychain native. Untuk konfigurasi pengembangan lewat lingkungan, isi `RAKIT_TERMINAL_AI_URL` dengan URL dasar API HTTPS (misalnya URL sampai `/v1`) atau HTTP untuk IP loopback. Isi `RAKIT_TERMINAL_AI_MODEL` dengan nama model. Bila diperlukan, `RAKIT_TERMINAL_AI_KEY_FILE` menunjuk file kredensial biasa dengan path absolut dan izin baca khusus pemilik. Aktifkan `RAKIT_TERMINAL_AI_HINTS=1` dan **Autosuggestions** untuk menerima saran command setelah prompt siap.

Ketik `?? ` di awal composer untuk bertanya. Konteks tambahan nonaktif pada awalnya. Saat konteks aktif, cuplikan command terakhir yang tersedia dapat disunting sebelum dikirim. **Explain error** di header dan menu blok gagal juga membuka peninjauan cuplikan. Saran otomatis hanya membawa nama command dan subcommand yang dikenal, exit code, penanda lingkungan, dan kategori hasil tetap. Jawaban tampil sebagai Markdown yang dapat disalin dalam pane. Tautan, gambar, dan HTML balasan dinonaktifkan. Konteks percakapan dibatasi pada direktori serta sesi yang sama.

Cuplikan proyek lokal bisa diikutsertakan dengan persetujuan terpisah dan dibatasi pada file teks yang relevan. Codex App Server dipakai ulang untuk thread sementara pada sesi aplikasi. Transport HTTP dan Codex memiliki fixture lokal. Alur GPUI, provider dan Keychain sungguhan belum diuji.

## Di luar scope

Fitur yang sudah dihapus dari RaKit tidak dihidupkan lagi: HTTP Check, Network Info, Quick Diagnose, Network Monitor, Speedtest, DNS Lookup, footer metrik, sidebar aplikasi. Rencana mode browser, konektor database yang belum ada, dan "AI Agent" di TODO lama juga bukan bagian dari paritas.
