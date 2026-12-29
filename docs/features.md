# Feature inventory

A feature earns ✅ when it has tests, works through its normal entry point in the app, and has documented limits. 🟨 means partial implementation or incomplete validation. ⬜ means unavailable. Test counts below describe past runs. Unless a section says otherwise, validation refers to macOS.

## Docker Manager

Dashboard dan halaman Containers menampilkan pohon yang sama dengan halaman Compose; grup dengan memori terbesar tampil pertama di Dashboard, dan tiap grup bisa dilipat. Klik status untuk menyaring daftar di Dashboard, klik baris untuk membuka halaman container, atau gunakan Restart, Start/Stop/Resume dan menu ⋯ di kolom terakhir. Jumlah image, volume dan network di sidebar dibaca saat halaman pertama dibuka. Proyek di halaman Compose dapat dilipat dan dicari berdasarkan nama proyek atau layanan. Logs memiliki nomor baris dan kolom pencarian terpisah sehingga filter daftar tetap tersedia saat kembali.

Shell container mengikuti pengaturan opasitas latar terminal sejak tab dibuka.

Buka lewat **Alt+5** (macOS **⌥5**), menu aplikasi, atau Command Palette → **Docker**. Status 🟨: diuji otomatis, tetapi tampilan dan klik di aplikasi yang berjalan belum diverifikasi.

| Halaman | Isi dan batasan | Status |
| --- | --- | --- |
| Dashboard | Status daemon, versi server dan CLI, context, jumlah container berjalan, dijeda dan berhenti, total CPU (persen dari seluruh CPU host) dan memori container, serta CPU dan memori host. | 🟨 |
| Containers | Nama, image tanpa digest, port dipublikasikan, status, uptime, CPU dan memori, hanya untuk container di luar Compose; bila semuanya milik Compose, halaman menunjuk ke Compose. Cari, filter status, urutkan. Klik baris membuka halaman container: Start, Stop, Restart, Pause/Resume, Logs, Shell, Inspect, Copy ID, link port, network, mount, dan Remove (hanya container berhenti). | 🟨 |
| Compose | Pohon project dan container dari label, dengan filter All/Running/Stopped, pencarian, status, port, memori, dan lipat per project. Baris project: Start/Stop (seluruh service) serta menu ⋯ berisi Project logs, Restart, Copy directory; Start/Stop/Restart hanya setelah direktori, berkas Compose, dan env file terbukti ada, dan selalu minta konfirmasi. Baris container: Restart, Start/Stop dan menu ⋯ (Details, Logs, Shell, Inspect, Pause/Remove, Copy ID), sama seperti di Containers. Tidak ada `up`, `down`, atau `build`. | 🟨 |
| Menu samping dan gerak | Tombol di header atau ⌘B (`docker:sidebar`) untuk mode ikon saja; pilihannya tidak disimpan. Animasi menurut D60. | 🟨 |
| Halaman project | Klik nama project. Breadcrumb di header, lalu status, jumlah service, network, umur, berkas, dan Start/Stop/Restart. **Structure**: diagram menurut `depends_on` (kiri mulai dulu, garis menuju yang membutuhkan), sorot saat disentuh, cari service, klik kartu membuka container. **Services**: tabel container dengan filter All/Running/Stopped. **Compose file**: editor hanya baca dengan pewarnaan YAML dan daftar service yang melompat ke barisnya (maks. 512 KiB, hanya daemon lokal). **Logs**: gabungan semua service, maksimal 8 container. | 🟨 |
| Halaman container | Aksi di kanan tab (Start/Stop, Restart, Pause, Terminal, Inspect, Remove). **Overview**: pemakaian, waktu dibuat/mulai/selesai, exit code, port, network, mount, direktori kerja, user, perintah dan environment (tersembunyi sampai diklik, D59; **Copy all** menyalin tanpa menampilkan). **Logs**. Terminal masih membuka tab terminal; tidak ada tab Files dan environment tidak bisa diubah. | 🟨 |
| Logs | Streaming langsung. Beberapa container diurutkan menurut waktu, dengan jam dan nama service berwarna; satu container memakai nomor baris. Cari, filter level (dari field `level`/`severity` atau kata kapital seperti `ERROR`) dan stdout/stderr, **Follow**, **Wrap** (awalnya aktif), **Time**, urutan terlama/terbaru, **Freeze**, klik dan Shift-klik untuk memilih lalu salin. Buffer maksimal 5.000 baris atau 4 MiB, satu baris maksimal 8 KiB. Tidak disimpan ke disk. | 🟨 |
| Images | Yang tidak dipakai tampil paling atas. Repository, tag, container pemakai, ukuran, umur, dan total ukuran. Repository dengan beberapa tag menjadi grup yang bisa dilipat. Filter All/In use/Unused (diganti bar pilihan saat ada yang dicentang). Pilih banyak lalu Delete (hanya image yang tidak dipakai, tanpa `--force`). Per baris: Run (container detached tanpa opsi, D58), Pull ulang, Remove. **Pull image** di toolbar membuka field reference dengan progres dan Cancel. | 🟨 |
| Volumes dan Networks | Yang tidak dipakai tampil paling atas (network bawaan setelah yang bisa dihapus). Tabel dengan checkbox, driver, container pemakai, umur, serta ukuran (volume) atau subnet (network). Pilih banyak lalu Delete, atau tombol hapus per baris; hanya yang tidak dipakai, dicek ulang sebelum menghapus. Network bawaan tidak bisa dipilih atau dihapus. Ukuran volume diukur dengan `docker system df` sekali per kunjungan (diulang bila ada volume baru). | 🟨 |

- Semua perintah memakai Docker CLI dengan argv terpisah dan `--context` yang dipilih di halaman. Context global Docker tidak diubah. Endpoint dibaca ulang sebelum setiap perubahan; bila sudah berbeda, perubahan ditolak.
- Pada endpoint selain `unix://`/`npipe://`, halaman menampilkan **Remote daemon**, semua perubahan dan pull meminta konfirmasi, dan port tidak menjadi link.
- Link port hanya untuk port TCP yang dipublikasikan ke localhost atau semua interface dan bukan port layanan non-web yang umum (misalnya 22, 3306, 5432, 6379).
- **Shell** membuka tab terminal yang menjalankan `docker exec -it … sh` (bash bila ada) langsung, tanpa zsh dan tanpa integrasi shell. Setelah dipulihkan, tab itu menjadi shell lokal biasa.
- **Inspect** menyamarkan nilai environment, argumen perintah, label selain Compose/OCI, opsi log dan driver, keluaran healthcheck, key yang berbau rahasia, serta kredensial di URL.
- Data dibaca ulang 5 detik setelah pembacaan sebelumnya selesai, hanya saat halaman terlihat. Menutup halaman menghentikan pembacaan, log, pull, dan perintah yang sedang berjalan. Meminimalkan jendela hanya menghentikan pembacaan dan log. Perintah yang sudah diterima daemon tetap dapat diselesaikan olehnya.
- Builder internal Kiri (label `dev.kiri.builder=1`) beserta volume state dan image-nya tidak ditampilkan, mengikuti Kiri.
- Daftar dibatasi 1.000 container dan 2.000 image, volume, atau network.
- Halaman Docker tidak dipulihkan saat aplikasi dibuka ulang; format `native-workspace-state.json` tidak berubah.

### Verifikasi Docker

Pada 29 Desember 2026 di Linux dengan Docker 29.10.2 dan Compose 5.8.1:

- `scripts/cargo-agent test -p rakit-core docker::` memakai fixture dan CLI tiruan: parsing, redaksi, daemon mati, permission denied, keluaran rusak, container berhenti, pembatalan, penolakan saat context berubah, dan buffer log.
- `scripts/cargo-agent test -p rakit-core docker:: -- --ignored` menjalankan siklus penuh pada daemon asli, hanya pada resource `rakit-test-<pid>` buatan tes, lalu membersihkannya. Butuh `alpine:latest` lokal.
- `scripts/cargo-agent test -p rakit-app docker` adalah test integrasi GPUI dengan CLI tiruan.
- Belum diuji: macOS, Docker Desktop, Podman, context jarak jauh, permission denied pada daemon asli, dan pull yang berhasil dari registry.

## Terminal UX dan produktivitas

Shortcut ditulis untuk macOS. Di Linux, `⌘` adalah **Super** dan `⌥` adalah **Alt**. Semua shortcut aksi bisa diubah di Keyboard Shortcuts, kecuali tombol filter di dalam panel history.

| Fitur | Cara pakai dan batasan | Status |
| --- | --- | --- |
| Filter history | Di `Ctrl+R`: `⌥D` folder ini, `⌥P` repository ini, `⌥H` host, `⌥S` berhasil atau gagal, `⌥T` rentang waktu, `⌥O` urutan (cocok, terbaru, paling sering, terlama), `⌥X` hapus filter. Filter bisa digabung dan selalu direset saat panel dibuka. Filter proyek tidak tersedia di pane SSH. `⌘↵` tidak menjalankan perintah dari host lain. Jumlah pemakaian dan durasi hanya sebanyak yang tersimpan di history. | 🟨 |
| Proyek terakhir | Repository Git tempat shell lokal bekerja muncul di layar terminal kosong dan di Command Palette (`projects:`). Klik membuka tab baru tanpa menjalankan perintah. Menu baris: sematkan, hapus dari daftar (folder tidak disentuh), buka workspace atau Project Startup terkait, dan cari folder yang dipindahkan. Folder `$HOME` tidak menjadikan seluruh subfoldernya satu proyek. Sesi SSH tidak dicatat. Maksimum 50. | 🟨 |
| Zen Mode | `⌘⌥Z` atau Command Palette. Menyembunyikan tab bar, rail tab, Explorer dan tombol judul; tombol **Exit Zen Mode** tetap terlihat. Pane, composer, Maximize Pane dan fullscreen tetap bekerja. Membuka Explorer atau halaman lain keluar dari Zen Mode. Tidak disimpan saat aplikasi ditutup. | 🟨 |
| Terminal mengambang | `⌘⌥T` atau Command Palette membuka satu shell lokal di jendela tersendiri, dalam proses yang sama. Shortcut yang sama membawanya ke depan atau me-minimize. Tombol pin mengaktifkan selalu di atas pada macOS dan X11; Wayland tidak mengizinkannya dan juga menentukan posisi jendela sendiri. Ukuran, posisi dan pin diingat. Menutup jendela mengakhiri shell, dengan konfirmasi jika sibuk. Tidak masuk layout tab. Tidak punya Explorer, panel Git, Command Palette, split atau pratinjau file. | 🟨 |
| Scroll tersinkron | `⌘⌥L`, tombol di header pane, atau Command Palette. Arah dan jarak scroll diulang ke pane lain yang tergabung dalam tab yang sama; tidak ada input yang dikirim ke shell. Dijeda untuk alternate screen dan program yang menangkap mouse. History yang lebih pendek berhenti di ujungnya sendiri. Status tidak disimpan. | 🟨 |
| Jalankan ulang block | Menu block **Rerun command** atau tombol di header block, hanya saat shell menunggu prompt. Draf composer tidak dihapus. Konfirmasi muncul jika folder atau koneksi berubah, atau perintah tampak merusak. Deteksi itu heuristik dan tidak lengkap. Perintah agent CLI tidak bisa dijalankan ulang. | 🟨 |

Validasi Linux memakai profil terisolasi dan test GPUI tanpa jendela dengan shell sungguhan. Belum diperiksa di aplikasi berjendela, di macOS, atau di Wayland; always-on-top X11, pemindahan antar monitor dan interaksi dengan Quake Mode juga belum diperiksa. Performa belum diukur dengan build release. Dua test Git worktree yang sudah ada gagal di mesin ini karena Git 2.34 tidak mendukung `git worktree list -z`.

## Alur proyek dan otomasi

Validasi Linux pada 29 Desember 2026 memakai profil terisolasi. Sebanyak 545 tes workspace lulus. Dua tes yang biasanya dilewati juga lulus saat dijalankan terpisah, yaitu pencetakan bingkai animasi dan integrasi PostgreSQL 16.4 dalam container sementara. Skrip instalasi dan pembersihan Linux lulus.

- GPUI tanpa jendela menguji shortcut buka ulang tab, pemilihan tugas proyek, dialog worktree, navigasi Agent Inbox dengan entri simulasi, batal dan konfirmasi impor alias dari konfigurasi uji, wiki-link, runbook dan EXPLAIN SQLite.
- Workspace lokal membuka dua shell dengan direktori berbeda. Pembatalan broadcast tidak menghasilkan berkas. Setelah konfirmasi, perintah menulis satu penanda di tiap direktori. Prompt interaktif menolak broadcast.
- Local Ports menemukan listener TCP milik proses anak, menolak identitas kedaluwarsa dan menghentikan proses uji lewat SIGTERM. PostgreSQL mengembalikan rencana Seq Scan langsung dari server. Tes Git membuat checkout terpisah dalam repositori sementara.
- Validasi visual X11 pada 29 Desember 2026 memakai profil terisolasi, tema gelap dan bahasa Inggris. Pada 1040 × 709, kartu tugas npm dan Makefile, pencarian palet, simpan dan buka workspace dua pane, Agent Inbox kosong, dialog cabang dan pilihan CLI worktree, konfirmasi broadcast serta tombol aksi Local Ports saat hover tampil. Broadcast dibatalkan dan tidak ada proses pengguna yang dihentikan.
- Pada 1040 × 709 dan 765 × 524, Notes menampilkan wiki-link, backlink dan tombol runbook. EXPLAIN SQLite menampilkan `SCAN demo` dan peringatan Full scan. Pada ukuran kecil, Send to terminal mengisi composer tanpa eksekusi. Menutup dan membuka lagi tab mengembalikan dua pane dan draf.
- **Perbaikan X11** diuji di jendela 765 × 524 dengan tema gelap berbahasa Inggris dan tema terang berbahasa Indonesia. Dialog impor SSH dan broadcast mengikuti tema. Penjelasan impor membungkus teks hingga opsi hostname dan proxyjump terlihat. Impor alias uji berhasil. Tab memindahkan fokus dan Escape membatalkan broadcast tanpa menghapus draf. Petunjuk terminal dan split menampilkan Super.
- Belum diperiksa secara visual di Wayland atau dengan CLI agent aktif. Animasi, SSH dan tunnel sungguhan serta pengiriman ke provider AI masih terbuka.

| Fitur | Cara pakai dan batasan | Status |
| --- | --- | --- |
| Direktori tiap pane | Layout memulihkan cwd lokal yang masih ada. Pane SSH tersimpan menunggu Reconnect dan hanya memakai cwd pada endpoint yang sama. | 🟨 |
| Buka kembali tab | Tekan `⌘⇧T` atau pilih **Reopen Closed Tab** di Command Palette. Maksimal 16 tab terakhir dalam memori. Split dan draf composer dipulihkan dengan proses baru. | 🟨 |
| Workspace proyek | Pilih **Save Active Tab as Workspace…**, beri nama, lalu cari namanya di palet. Satu tab menyimpan split, cwd, referensi host, tunnel aktif dan profil database terhubung. Draf yang cocok dengan Saved Command biasa dipulihkan tanpa dieksekusi. Nama yang sama tidak ditimpa. | 🟨 |
| Project Startup | Siapkan satu pane per layanan di folder lokalnya. Isi tiap composer dengan Saved Command biasa tanpa menekan Enter, lalu pilih **Save Active Tab as Workspace…**. Di Command Palette pilih **Start project · nama workspace**. RaKit membuka tab baru dan menunggu shell siap hingga sekitar 10 detik. Tinjau nomor pane, folder, dan perintah, lalu konfirmasi sekali. Batal membiarkan tab dan draf terbuka. Pane tanpa draf dilewati. Perintah harus satu baris, maksimal 1.023 byte. Jika pengiriman terhenti, periksa tiap pane sebelum mencoba lagi. Opsi ini hanya menjalankan perintah lokal. Buka workspace biasa untuk memulihkan tunnel dan database tanpa menjalankan perintah. | 🟨 |
| Tugas proyek | Layar terminal kosong dan grup **Project tasks** menawarkan skrip npm dan target Makefile literal dalam cwd lokal. Batas tiap berkas 64 KiB dan 128 tugas per sumber. Pilihan mengisi composer. | 🟨 |
| Git worktree | Tekan `W` di dialog Git lokal. Pilih nama cabang baru dari HEAD dan CLI agent. RaKit membuat direktori saudara `<repo>-<cabang>`, lalu membuka tab dan memeriksa cwd sebelum menjalankan agent. Menutup tab tidak menghapus worktree. | 🟨 |
| Resolver konflik Git | Di dialog Git lokal, pilih berkas pada grup **Conflicts**. Lihat Current, Incoming, Base (opsional) dan Result yang bisa disunting. Terima salah satu atau kedua sisi (Ctrl+Alt+1, 2, 3; ⌥⌘1, 2, 3 di macOS), reset (Ctrl+Alt+0 atau ⌥⌘0), pindah konflik (Alt+Atas/Bawah), urungkan, **Save Result** (Ctrl/Cmd+S), lalu **Mark as Resolved** (Ctrl/Cmd+Enter) untuk stage setelah konfirmasi. Tidak ada commit atau kelanjutan merge/rebase otomatis. Lihat [batas resolver](#resolver-konflik-git). Diperiksa di Linux X11 (layar virtual, profil terisolasi); macOS dan Wayland belum. | 🟨 |
| Worktree Manager | Klik ikon cabang di toolbar dialog Git lokal untuk melihat cabang, folder, dan status setiap worktree (maksimal 500). **Buka** membuat tab terminal tanpa menjalankan agent. **Hapus** meminta konfirmasi dan mempertahankan cabang. Worktree utama, aktif, terkunci, hilang, bare, atau tanpa cabang tidak dapat dihapus. RaKit juga menolak penghapusan jika pane masih memakai folder atau Git menemukan perubahan, berkas yang belum dilacak, atau berkas yang diabaikan. Klik ikon muat ulang di judul dialog untuk memperbarui daftar. | 🟨 |
| Agent Dashboard | Pilih **Dasbor Agen** di menu ruang kerja atau palet perintah. Cari nama atau direktori, lalu saring lewat chip status serta pilihan agen dan proyek (muncul bila pilihannya lebih dari satu). Agen yang menunggu tampil paling atas. Klik kartu untuk membuka pane, **Kotak masuk agen** untuk daftar ringkas atau **Kelola Worktree** untuk repositori lokal. | 🟨 |
| Agent Inbox | Buka **Agent Inbox** di palet atau ketik `agents:` untuk melihat status dan berpindah ke pane agent. | 🟨 |
| Broadcast | Isi satu draf lalu pilih **Broadcast draft to all panes in this tab**. Konfirmasi menampilkan perintah dan tujuan. Hanya sekali kirim, maksimal 1.023 byte, ke semua split yang terlihat di tab aktif. Semua shell harus siap, tanpa prompt autentikasi atau draf lain. Pengiriman bisa berhenti di tengah jika pane berubah. | 🟨 |
| Local Ports | Tombol **Terminate** meminta konfirmasi sebelum mengirim SIGTERM. System Monitor memeriksa kepemilikan dan identitas proses. Proses dapat mengabaikan sinyal. | 🟨 |
| Impor SSH | Di Host, pilih **Import ~/.ssh/config**. Tinjau alias dan nama opsi sebelum impor. Nama eksplisit yang belum tersimpan ditambahkan sekaligus. Pola dan Include dilewati. Resolusi alamat, user, port dan opsi lain tetap mengikuti OpenSSH ketika terhubung. | 🟨 |
| EXPLAIN | Editor query SQLite dan PostgreSQL menampilkan pohon rencana tanpa ANALYZE, menandai pemindaian penuh dan menawarkan tinjauan SQL AI bila aktif. | 🟨 |
| Wiki-link | Ketik `[[` di Notes untuk melihat saran. Tautan dan **Backlinks** membuka catatan terkait. Untuk judul ganda gunakan jalur seperti `[[/Tim/Rilis]]`. | 🟨 |
| Runbook | Di Live Preview atau mode baca Notes, **Send to terminal** mengisi composer kosong dari blok shell. Di terminal, pilih satu atau beberapa blok lalu **Save commands as note…** dan tinjau sebelum menyimpan. Output terminal tidak disertakan. Periksa kembali rahasia dalam perintah karena penyaring hanya mengenali pola tertentu. | 🟨 |

### Validasi Dasbor Agen

Pada Linux dengan profil terisolasi, tes GPUI membuka dasbor dari palet, menjalankan dua CLI simulasi bernama `codex` di PTY, mengeklik pane kedua, lalu memeriksa sesi yang berhenti dan pane yang ditutup. Lima siklus buka-tutup memeriksa pelepasan referensi kolom pencarian dan filter serta sinyal pembatalan Git. Tes unit mencakup filter status, agen, dan proyek, pencarian, serta dua direktori dalam satu worktree. Tes Worktree Manager juga lulus pada Git 2.34.1 dengan format tanpa `-z`.

Validasi visual di macOS dan Linux, hook penyedia sungguhan, SSH, dan pengukuran `phys_footprint` versi rilis masih terbuka.

### Resolver konflik Git

Versi Base, Current dan Incoming dibaca dari stage index (dengan filter checkout), lalu digabung dengan `git merge-file` bawaan. Merge driver eksternal tidak dijalankan. Jika berkas di disk sudah berbeda dari hasil merge Git, Result dimulai dari berkas tersebut dan **Start from versions** menawarkan hasil gabungan ulang. Selama rebase, Current adalah base baru dan Incoming adalah commit Anda yang diterapkan ulang.

Sebelum menulis atau stage, RaKit memeriksa ulang HEAD, status operasi, stage index serta isi dan izin berkas. Penulisan bersifat atomik, mempertahankan izin dan akhir baris (LF atau CRLF), dan menolak path yang melewati symbolic link. Draf yang belum disimpan bertahan saat berpindah berkas atau tab. Menutup dialog atau keluar aplikasi meminta konfirmasi.

Batasan:

- Tab Git mengikuti bahasa aplikasi. Editor konflik menyisakan hingga empat baris konteks di dekat kursor sesuai tinggi panel.
- Hanya repositori lokal. Pane SSH menampilkan grup Conflicts tanpa resolver.
- Penyuntingan per baris hanya untuk teks UTF-8 hingga 512 KiB dan 20.000 baris. Berkas biner, berkas besar, modify/delete, serta add/delete diselesaikan dengan memilih satu versi atau menghapus berkas (maksimal 64 MiB).
- Konflik submodule, symbolic link, dan folder/berkas tidak didukung.
- Draf hanya ada di memori dan hilang jika aplikasi berhenti paksa.
- Penulisan atomik mengganti inode: hard link dan extended attribute tidak dipertahankan. Masih ada jeda sangat singkat antara pemeriksaan terakhir dan `rename`.
- Setelah merge yang hasilnya identik dengan Current, tombol Commit tetap nonaktif karena tidak ada perubahan staged. Selesaikan lewat terminal.
- Belum diperiksa di Wayland atau macOS (termasuk pintasan ⌥⌘).

Tes pada 29 Desember 2026 (Linux, Git 2.34): fixture repositori sementara untuk merge, rebase, cherry-pick, revert, stash, banyak konflik, biner, modify/delete, add/add, Unicode, CRLF, perubahan eksternal, symbolic link dan merge driver, serta tes GPUI tanpa jendela termasuk ukuran 640 × 420.

Pemeriksaan aplikasi (build debug, X11 virtual, profil terisolasi): dua konflik teks diselesaikan lalu di-stage tanpa commit, tampilan biner dan modify/delete, mode Bandingkan, jendela 800 × 560, serta tema gelap dan terang.

## Linux

🟨 **Experimental.** An isolated debug build on Ubuntu 22.04 x86_64 opened an X11 window, ran Zsh and quit normally. The Wayland backend compiled but has yet to run in a Wayland session.

### Desktop and terminal

- The window ID matches the desktop launcher. On X11, `xprop` confirmed the 64×64 RaKit icon and `WM_CLASS` during `make run`. Installation tests check the icon and `StartupWMClass`. The Wayland dock still needs a visual check.
- The local shell requires `/bin/zsh`. RaKit disables Powerlevel10k Instant Prompt so completion messages and the first prompt reach the terminal immediately. The theme still loads.
- Tabs start at the left edge of the window. The font picker lists installed fonts. If a preferred terminal font is missing, RaKit uses an available monospace font and keeps the saved preference.
- Super replaces Command. RaKit suppresses repeated Super shortcuts. The terminal also accepts Ctrl+Shift+C/V for copy and paste. X11 distinguishes left and right Alt for Meta. Wayland treats them alike. Database inputs use Ctrl+A, Ctrl+C and Ctrl+Enter. Query results use locale-aware ICU text sorting. Notes and SFTP context menus support keyboard navigation.
- Quake uses an X11 global hotkey and opens at the top center at the configured size. On Wayland, enable Quake manually and authorize the shortcut through the GlobalShortcuts portal if available. The compositor controls positioning and blur. RaKit reads GNOME animation preferences at startup.
- The system tray uses StatusNotifier over D-Bus. Its menu shows CPU, memory and network statistics. With the tray active, X11 supports hiding the taskbar entry and closing to the tray. On Wayland, RaKit requests minimization. The tray icon and hotkey activation still need live testing.

### Monitoring and networking

- System Monitor reads CPU, RAM, swap, memory pressure (PSI), storage, network, process start times and bytes read and written. PSI measures stall time over the last ten seconds, with warning and critical thresholds of 1% and 10%. Process termination uses pidfds and is limited to the current user's processes.
- RaKit groups applications and takes icons from X11 windows that expose a PID and icon. Users can open an executable's location in the file manager. On glibc systems, RaKit can also return unused memory to the OS.
- Sensors depend on sysfs and, for NVIDIA, `nvidia-smi`. Missing readings stay blank. **CPU time share** measures each process's share of visible CPU time. **Est. CPU W** allocates CPU power by that share. This estimate is distinct from macOS Energy Impact.
- **Network Tools → Local Devices** shows IPv4 ARP and IPv6 neighbor entries from `iproute2`, including IP, MAC, interface and kernel state. Names come from `/etc/hosts` or cached reverse mDNS lookups via `resolvectl --network=no` for the first 256 entries. The visible tab refreshes every five seconds. Unrecorded devices are absent and stale entries do not prove reachability. **Local Ports** lists this computer's TCP and UDP sockets.
- Traceroute uses the system package or `~/.local/bin/traceroute`. Port Scan and IP Scanner are macOS-only.

### Packaging and validation

Linux targets include a development watcher, per-user installation and Debian packaging via `make bundle-linux`. Local tests cover PTYs, resize, child termination, Notes, Explorer, local SFTP, askpass, file preview, loopback Ping and Local Ports. Linux Git tests cover rebase, protection of conflicted indexes, HEAD markers and merge diffs on Git 2.34.1. Remote history tests use a local simulation. SFTP downloads that overwrite a local file on Linux check its contents at preview time and again before replacement. Live SSH on Linux remains unverified.

## Phase 0

The local terminal foundation includes a PTY, Zsh hooks and compact scrollback for 20,000 lines. Early checks covered Zsh input, Vim, less, htop, launching Claude Code, cleanup, dead keys, accents, reflow, selection and search. CJK input and formal benchmarks remain open.

The [Linux pilot](benchmark.md) covers composer and TUI input, long output, scrolling, tabs, splits and cleanup. The PTY worker checks less often while idle. The decoder skips integration marker searches for chunks known to contain none. Scrollback reuses style lists when archiving rows and avoids a second reset when the new cell already has the right background.

## Phase 1 — Core terminal

| Feature | Status |
| --- | --- |
| Local interactive login Zsh, user `ZDOTDIR`, working directory and descendant cleanup | 🟨 |
| ANSI, true color, wide and combining characters, alternate screen and 100–20,000 scrollback lines | 🟨 |
| DSR, DA and OSC replies, bracketed paste, application keyboard modes and mouse tracking | 🟨 |
| Direct TUI input, IME and Option as Meta | 🟨 |
| Multiline composer, soft wrap, undo/redo, serialized submission and per-pane drafts | 🟨 |
| Command blocks with working directory, duration, exit status, copy, folding and sticky headers | 🟨 |
| Selection, copy, paste, Smart Select and links | 🟨 |
| Tabs and splits, up to 4 panes per tab and 16 overall, directional focus, maximize and close confirmation | 🟨 |
| Save and restore layouts | 🟨 |
| Default shortcuts, page contexts and `keybindings.json` | 🟨 |
| Light and dark themes, font, size and cursor | 🟨 |

Terminal, Notes, Database and System Monitor shortcuts follow the active page. Pages can reuse the same shortcut. Workspace shortcuts such as opening Settings and switching pages remain available across pages.

## Phase 2 — Extended terminal

| Feature | Status |
| --- | --- |
| Shell (PS1) editor at the original prompt | 🟨 Linux GPUI tests cover ⌘Delete, forward deletion, selection, Shift+Enter, cut/paste, undo/redo, Ctrl+R and switching to interactive programs. macOS rendering, IME and live SSH remain open. |
| Shell (Raw) for shell plugins and key bindings | 🟨 Profile selection tested. Keystrokes go directly to the PTY. |
| SQLite history, prefix ↑/↓, Ctrl+R and autosuggestions | 🟨 |
| Static Fig completions, paths, Git, Makefiles, variables and aliases | 🟨 |
| Find, block filters, bookmarks and Command Timeline | 🟨 |
| Tab reordering, dragging panes between tabs, vertical tabs, pins and colors | 🟨 |
| Explorer, preview, editing and Global Search | 🟨 |
| Git Changes, History, Branches, Stashes, Pull Requests and commit actions | 🟨 |
| Saved Commands and templates | 🟨 |
| Command Palette and Recent | 🟨 |
| Quake global hotkey, animation, full screen and multiple displays | 🟨 |
| Long command and Codex notifications, agent images, agent bar, status, context sharing and custom agent commands | 🟨 |
| Terminal Background, opacity, blur, ligatures and thin strokes | 🟨 |
| Settings, 100 themes, theme import/export, English and Indonesian | 🟨 |

### Input and shell integration

**Settings → Terminal → Input** applies to new tabs and connections.

- **RaKit** (`rakit`, default) uses a floating composer and command blocks. On focus, an accent light travels around the border once in 700 ms unless Reduce Motion is on. The composer shrinks while a command runs and returns when it finishes.
- **Shell (PS1)** (`shell`) keeps the original prompt and output in the grid. At an integrated prompt, the editor appears at the cursor without the floating card. It shares composer selection, word and subword navigation, history, suggestions, completion, syntax colors, paired punctuation and submission rules. ⌘Delete deletes to the beginning of the line, Fn+⌘Delete to the end. Shift+Enter inserts a newline. When scrolled above the prompt, the first Enter brings the draft back into view without running it. Interactive programs, alternate screens and sessions without prompt markers receive PTY input.
- **Shell (Raw)** (`raw`) sends keystrokes straight to the PTY so shell widgets, bindings and completion can handle them. Output stays in the grid.

Ctrl+R and Ctrl+Space respect shortcut overrides. Option+. retrieves the last argument with Option as Meta enabled. Smart Select works in the composer and block output. Home/End move to draft boundaries. Shift+End, Cmd+Shift+→, Ctrl+E, Cmd+Backspace and Cmd+Delete use logical line boundaries. Ctrl+U and Ctrl+K cut logical line text for Ctrl+Y. Inline suggestions can span lines and wrap from the left as the composer grows. Wrap width and SSH history suggestions still need live checks.

History combines RaKit entries with the tail of the local `HISTFILE` in memory. Ctrl+R uses fuzzy search and shows directory, duration and exit code when available. Completion pauses for heredoc delimiters and bodies. Command substitution, backticks and process substitution use the innermost command context. Local `ssh` completions use saved hosts, `~/.ssh/config` and `known_hosts`. SSH completion reads Makefile targets and Git aliases on the server.

After a ready local shell exits, cleanup runs and the pane starts a new PTY. The pane retains its draft and blocks. Output without a final prompt stays in memory with an Unknown status.

### Output, tabs and navigation

- Virtualized block rows account for dividers and headers. Long logical lines wrap to pane width within the block retention limit. Running commands use the terminal grid. Find counts live grid matches and navigates to the visual line containing each result. Selection and copying stay within the originating pane. Click or use the context menu to open plain HTTP(S) and OSC 8 links.
- The Explorer sidebar includes Command Timeline with search, status filters and jumps to blocks. Ctrl+3 opened it in a native window.
- Tabs support keyboard focus and reordering. A full-size preview follows the pointer during a drag, a line marks the destination and the strip scrolls at the edges. Escape cancels. Previews and drafts follow their pane. Closing a pane, tab, window or the app asks for confirmation when file drafts exist.
- The Command Palette uses Skim scoring for fuzzy fallback. SSH lists saved endpoints and supports connection and Recent. Notes opens notes and Database opens connection profiles. Writable profiles also offer New SSH host and New note. Terminal lists New Tab, Split Right, Split Down, Maximize Pane and Close Pane with shortcuts. A single empty pane has clickable split hints at the top right. The Terminal group and split hints still need native window checks.

### Explorer and file preview

- Enter previews the selected ⌘F result. Dropping Finder files onto a folder copies them there.
- A terminal supports up to 16 preview panes with multiple tabs each. Click a tab to switch or drag to reorder without changing the active file. A dot marks drafts and × closes a tab. The open files menu helps in narrow panes. Unchanged content preserves cursor position and undo history. Saves run per file. A saving tab cannot close or move to another pane until the save finishes. Local pane and tab layouts return after restart.
- Drag the left header handle to move a whole pane with its tabs. Target pane edges split that pane, while outer edges split the whole workspace. A highlight shows the destination. Escape cancels. Drag one tab to an edge to split or to another preview's center or tab strip to merge. Drag dividers to resize and double-click a header to maximize or restore.
- Source mode folds brace blocks with Cmd+Option+[ and Cmd+Option+]. Local and SSH image previews show pixel dimensions, Fit and 100%, including BMP and ICO. Syntax colors follow the theme. Markdown displays Mermaid and LaTeX as text (D33).

### Git

- The compact toolbar has one History search box for message, author, hash (at least four characters) and filename. Pull Requests has a status dropdown and a full empty view. Changes defaults to a tree. New files show line numbers.
- Changes shows side-by-side diffs in the terminal font with syntax colors. Each side contains only its own lines. Curves between the number columns connect changes and taper to insertion or deletion points. Colors distinguish edits, additions and deletions, with changed words highlighted. Click a collapsed context bar to expand unchanged lines, including the tail after the last hunk.
- Modified files offer **Stage hunk** under Unstaged and **Unstage hunk** under Staged. Both update only the index and reject a diff that changed after display. Stage new, deleted and renamed files as whole files.
- The header shows line counts, change position and previous/next arrows. Click the right edge markers to jump. Both sides scroll horizontally together with fixed line numbers. The file list fits the window until manually resized. Double-click its divider to restore automatic width. Hover over a file or folder for its full path.
- Commit rows show a conventional commit type chip, author avatar and short date. Hover for the full title. Arrow keys switch tabs when the tab strip has focus. History, Branches and Stashes request another page near the end of the list. Commit and branch lists support multiple selection and keyboard navigation.
- Rebase Onto, Squash/Fixup and Compare call the Git backend. The commit menu copies full Git details or saves a patch. Mutations capture HEAD and refs before confirmation or form entry. Commit dialogs show the branch, hash and consequences. Squash and Edit Commit Message keep multiline drafts on failure. Stash and continue accepts an optional message and defaults to reapplying the stash.
- Git Changes can request an editable commit message from the selected AI provider. It sends names and statuses for up to 32 files, staged files first. The user initiates the commit.

### Settings, windows and agents

- **Settings → General → Language** applies the Indonesian dictionary to Terminal UI with English fallback. A visual review of every screen remains open.
- **General → Appearance** sets UI font size from 90% to 120% (`general.uiFontScale`). The composer and grid use Terminal font size. Writable profiles save changes. Customize previews names, theme colors and 16 ANSI colors in Light/Dark slots before Apply. Community colors follow D26. Option as Meta reads the modifier side from AppKit. Both customization and modifier handling need native window checks. The PS1 example reads a real prompt from a separate Zsh PTY with a timeout.
- The minimum window size is 640 × 420 pt. Restart restores normal window size, position and display from the active profile. The empty terminal shows a greeting, recent folders, SSH hosts, saved commands and shortcuts (D40). This screen still needs GUI verification.
- **Terminal Background** offers Custom Image, 35 ASCII animations (D47) and Off. Photos respect opacity even in empty panes. Adjust zoom from 10% to 300% and horizontal and vertical position. Saving fills exposed space with the terminal background color. The crop uses the pane aspect ratio when Settings opened. Resizing can crop the edges again. Legacy motif settings display ASCII Rosette.
- **Quake** uses Off, Slide, Fade or Genie for opening and closing. Reduce Motion disables transitions. On macOS the main window hides its controls and becomes a non-activating `GPUIPanel` over other Spaces and full-screen apps. Switching focus to another app dismisses it. Panel focus, IME, full-screen Spaces and multiple displays need macOS checks.
- Recognized CLI agents keep their own input and expose an agent bar with attachment, Explorer and Git actions. Local image attachments replace the clipboard and simulate Ctrl+V (D18). Code selections and Git review context can be pasted into the agent without submitting. Extra agent commands are recognized only in local sessions.
- Long commands and Codex events use GPUI system notifications. With the window active, Codex events in other tabs show a badge and toast. **Settings → Terminal → Agents** offers a copyable SSH relay configuration.

### Phase 1 and 2 validation on December 26, 2026

The locked workspace test run passed 460 tests. An isolated native window run exercised the main paths then present except Quake, notifications and agents. Each row still has unchecked behavior.

**Outstanding native window checks**

- IME including CJK, Option as Meta, Quake, notifications and agent workflows.
- Shell restart after `exit`, scrollback limits and reflow, the 16-pane limit, opening links, Smart Select and `keybindings.json` overrides.
- Fonts, size, cursor, opacity, blur, background photos, theme import/export, ligatures and thin strokes.
- Path, variable and alias completion, prefix ↑, bookmarks, New file, image preview, Stashes, some Git actions, editing and deleting saved commands and Palette Recent.

**Known limits**

- Application keypad mode is unsupported. Bracketed paste strips embedded ESC characters.
- Paste and submit enforce the 64 KiB draft limit. Typing can exceed it.
- Jika cwd lokal sudah tidak ada, pane memakai direktori awal. Layout yang gagal dimuat hanya memberi pemberitahuan.
- Commands beginning with a space never enter history. Find and filters use Rust regex syntax.
- On macOS, local deletion checks file identity immediately before invoking `/usr/bin/trash`, without a staging directory.
- The Palette has no Retry. Recent identifies notes by path or title.
- Quake shares the main window. Notifications have no custom sound. Blur is an on/off setting.
- “lines”, “Version” and the Settings search placeholder still ignore language selection.

## Phase 3 — SSH

| Feature | Status |
| --- | --- |
| Host vault, password files, askpass and host ordering | 🟨 |
| SSH terminal, Bash/Zsh integration, manual SSH and reconnect | 🟨 |
| Remote history, completion, Explorer, Git, file uploads and agent images | 🟨 |
| Loopback port forwarding | 🟨 |
| Dual-pane SFTP, queue and remote-to-remote transfers | 🟨 |
| Offer to save a host or password after a manual login | 🟨 |

### Saved hosts and manual connections

Open SSH with ⌥3, the workspace menu or Command Palette. Host search includes explicit ports. **Open in SSH** from Network Tools fills the search for an existing address. Drag cards or press Alt+↑/↓ to reorder. Arrow keys move between cards and Home/End jump to the first or last host. The responsive grid creates cards only for needed rows. Drafts and Remove confirmations survive leaving the page. Focus returns to the last available control. Mixed local and SSH layouts restore tabs and splits.

- **Saved host.** Opening a vault card starts a dedicated SSH PTY. The connection screen shows PTY preparation, connection opening and elapsed time. With a saved password, RaKit prefers password and keyboard-interactive authentication and disables public key authentication for that launch. Terminal, SFTP and Port Forwarding share the profile's SSH password files (D34–D35). Re-enter older native Keychain passwords through Edit host.
- **Manual login.** In local Zsh, `ssh host` and recognized interactive options enter SSH in the same pane. RaKit checks configuration with `ssh -G` (five-second timeout), opens the connection and starts the remote shell. The screen reports observed stages and elapsed time. Authentication output and banners reveal the interactive terminal immediately. After `exit` or failed login the local prompt returns.
- **Plain OpenSSH.** Existing shell functions, `command ssh`, remote commands, tunnels, custom multiplexing and noninteractive sessions bypass the wrapper's integrated session. They do not gain RaKit remote tools by matching a saved host.

### Authentication and save offers

- Both integrated terminal paths use askpass for in-pane host key confirmation, passwords, passphrases and verification codes. Cancel or Escape aborts login. Answers remain in memory. Jump host questions can still appear in the terminal. Plain OpenSSH, SFTP and Port Forwarding do not use the pane dialog.
- For a typed command, a saved password requires an explicit matching username (`user@host` or `-l user`) and case-insensitive address match. An explicit vault port must match the resolved port. If the vault port is unset, the command must omit the port or specify 22. Other authentication methods can run first. RaKit scopes askpass to the SSH child of the pane shell, supplies the saved password once and forces `StrictHostKeyChecking=ask` when using it. There is no separate opt-out.
- After a **manual** integrated login reaches a Zsh or Bash 4.4+ prompt, RaKit checks the target once. **Save** opens a prefilled host form. A password entered in the dialog can populate the masked field for a new host or an existing matching username with no stored credential. Saving the form writes it to disk. Launching a vault card does not trigger the manual save offer.
- A read-only profile, ignored target or matching host with credentials suppresses the offer. **Don't ask for this host** keeps up to 200 entries in `ssh-ignored.json` in the profile root, evicting the oldest first. Remove an entry to restore offers.
- The manual wrapper skips the save target and saved password lookup for `-i`, `-J`, `-F`, `-o`, `-b`, `-c`, `-m` and `ssh://` destinations. Attached options such as `-p2222` bypass integration. Separate `-p 2222` is supported. A command can still receive pane dialogs even when it supplies no save target.

### Integrated tools and attachments

Both saved and manual connections use Zsh or Bash 4.4+ integration and the pane's private OpenSSH channel. Once ready, the default input mode provides the composer and command blocks. SQLite history separates sessions by reported shell, user and host. The tail of remote shell history is added in memory. Completion reads the remote shell catalog, paths and Git refs.

- The SSH composer rejects Bash lines above 1,023 bytes and retains the draft. Long, multiline or tabbed Zsh drafts wait for the Zsh widget. The draft clears after shell acknowledgment and ZLE editor closure. Timeouts, cancellation and connection changes preserve it. Loopback tests covered a 60 KiB draft with Unicode, tabs and lines beginning with `~.`.
- Predictive echo (D44) underlines direct grid input before the server replies on slow connections. A terminal test used a real server at about 200 ms ping. App rendering remains unchecked.
- Explorer shows the tree, Git status and text previews. Drag a file or folder to its originating terminal to insert a quoted path. Name and content search require remote ripgrep. Editing, saving, file actions and image previews up to 8 MB are available.
- Dropped or pasted local files use the current pane's SFTP subsystem on either integrated connection. RaKit uploads up to 16 regular files totaling 16 MiB to a private remote directory under `/tmp/rakit-images-…` and inserts the resulting paths. It preserves filenames and disambiguates duplicates. Without the tools channel, uploads are unavailable.
- Agent images require a recognized remote agent with bracketed paste. RaKit limits input to 16 images and 16 MiB per batch before compression, then checks the prepared size again. It uploads the images and pastes remote paths or file URLs according to the agent, without submitting. Delivery checks the session, prompt and agent again.
- Remote Git includes Changes, History, Branches, Stashes and Pull Requests. Changes supports diffs, new file previews, stage/unstage, discard and commit. Branch, commit and stash actions use the pane connection. Mutating helpers require remote Bash. Pull Requests uses the local GitHub CLI.

### Port forwarding and SFTP

- Responsive tunnel cards show local address, destination, status, Start/Stop, Edit, Remove and reordering. Escape closes the host dropdown and keeps the tunnel draft. Hiding the view stops polling while tunnels continue running. Loopback tests passed HTTP through a tunnel and checked listener release after Stop and backend shutdown.
- SFTP provides two panels, file operations, cross-panel drag, AppKit context menus, accessible table roles, shortcut tooltips, previews and a serial queue. On interruption the worker closes the transfer connection and tries a fresh destination connection to remove the job's `.part` file. If unavailable, cleanup retries on destination reconnect while the app runs. The retry queue lives in memory.
- Quit cancels transfers and pending SFTP connections, stops tunnels and waits for Terminal workers before quitting GPUI. A GPUI hook handles other exit paths.

### SSH validation

A recorded run passed 276 library tests across `rakit-core`, `rakit-ssh` and `rakit-terminal`. Integration tests used temporary profiles, loopback OpenSSH, fixture keys and a test build copy with client configuration passed via `ssh -F`.

- Isolated tests covered host creation, editing, deletion, SQLite ordering, mock credential rollback and navigation with 500 hosts. Headless GPUI covered ⌥3, arrow navigation across SSH tabs, Escape, reopening and Quit.
- Mock clients exercised the Zsh wrapper, askpass, prompts, target parsing, password matching and ignored hosts. Loopback `sshd` confirmed host key and password prompt wording with OpenSSH 8.9. The save bar, form, dialogs and manual password reuse still need live macOS checks.
- Loopback checks read Explorer and Git after reopening a saved session and after manual SSH. SFTP tests covered uploads, downloads, overwrite confirmation, relay over two SSH connections and cancellation cleanup, including a failed initial cleanup followed by reconnect. Local tests covered cancellation, file operations and panel token isolation.
- AppKit interactions, VoiceOver, native drag gestures, password login, MFA, ProxyJump and end-to-end connections beyond loopback remain open. The separate predictive echo test covered only that behavior.

## Phase 4 — Network Tools, System Monitor and menu bar

| Feature | Status |
| --- | --- |
| Ping and incident history | 🟨 |
| Traceroute and Local Ports, plus Port Scan and IP Scanner on macOS or Local Devices on Linux | 🟨 |
| System Monitor metrics, process tree and process actions | 🟨 |
| Menu bar popup, latency and network speed | 🟨 |

### Network Tools

Open Network Tools from the application menu, Command Palette or ⌥1. On macOS the five tools share SQLite host history, **Settings → Network Tools** and host handoff between tools and SSH. Saving hosts, history and settings requires a writable profile. Startup resumes Ping only with an explicitly saved `ping.resumeOnStartup` preference and a writable profile. Tabs use segmented navigation, shared fields and tables without row separators. Ping has a labeled Add host action and compact start and stop controls.

The `rakit-network` tests passed. Native window and real LAN checks remain open. Ping notifications, Local Network permission and Bonjour names require an app bundle on macOS.

### System Monitor

Open the dashboard from the workspace menu or Command Palette; it has no default shortcut. The macOS collector supplies eight metric cards, a process tree and PID details. Card order, width and visibility share a SQLite table. Isolated tests covered saved layouts containing the GPU column, metric collection, PID details and terminating a test child. Visual checks remain open. See [Linux](#linux) for collector differences.

### macOS menu bar

**Settings → General → Menu Bar** uses the `systray` key. Left-click opens System Monitor below the item. Right-click offers Open RaKit and Exit. Latency comes from an active Ping. Speed sums downloads and uploads across `en*` adapters.

While open, the popup reads CPU, GPU, RAM, network and latency, with eight-sample charts and configurable expandable sections. Ping, SSH and Notes open directly from their sections. Database shows a profile summary. The popup and main window derive colors the same way (D26).

An isolated check in English with the dark Aura theme covered collapsed sections, expanded Top Processes, CPU and RAM popovers, the context menu and click-to-toggle behavior. Light themes, Indonesian, expanded Ping, SSH, Notes and Database sections, VoiceOver and multiple displays remain unchecked.

## Phase 5 — Notes

| Feature | Status |
| --- | --- |
| Folder Explorer, create, read, update, delete, trash, import and search | 🟨 |
| Source editor, autosave and disk conflicts | 🟨 |
| Live Preview with inline table editing | 🟨 |
| Reading view with GitHub Flavored Markdown, filtered HTML and code highlighting | 🟨 |

Open Notes with ⌥2, the application menu or Command Palette. Notes live in the active profile's `notes/` directory. Each file must be UTF-8 Markdown up to 64 KiB, without NUL characters or hard links. During parsing the editor sorts Markdown markers and styles so each line checks only potentially overlapping spans. Tests cover nested styles across lines.

Storage and headless rendering tests cover editing, autosave, tables and Explorer focus after search. Isolated macOS window checks covered workspace menu order, Live Preview, Source, Reading view, the native editor context menu, checklists, entering and leaving cell editing, dragging between folders and quitting and reopening after edits.

- Reading view and Live Preview filter HTML. Native formatting applies, so `kbd` looks like code. Mermaid and LaTeX remain plain text (D33).
- Explorer scrolls during edge drags. Cancellation and scrolling with a stationary pointer at the edge still need native checks.
- Editor tests cover IME composition, size limits and undo. macOS CJK input and AI with a live provider still need window checks.
- The menu bar popup lists folders and direct note counts without reading Markdown content.

## Phase 6 — Database

| Feature | Status |
| --- | --- |
| Connection vault, URL import, catalog, structure and diagrams | 🟨 |
| SQL highlighting, completion, formatting, snippets and query files | 🟨 |
| Virtual data grid, editing, insertion, deletion and export | 🟨 |
| SQLite and PostgreSQL | 🟨 |
| Other connectors, removed under D33 | ⬜ |

Open Database with ⌥4, the workspace menu or Command Palette. **Add Database Connection** offers SQLite and PostgreSQL. Unsupported profiles remain in the vault but cannot open. The initial SQLite migration includes profile, snippet and SQL file target tables. The application ID is `0x52614b74` and the schema version is `1`.

### Workspace and navigation

- The workspace supports up to 12 tabs and scrolls the active tab into view. Left/Right move focus and activation together. Home/End select the first or last tab. Option+arrow or drag reorders tabs. Shift+F10 opens the focused tab's menu.
- A running query must finish or stop before its tab closes. Close All and Close Others wait for changed SQL files to save and ask before discarding unsaved drafts. Focus returns to the active tab, New query or Explorer.
- Explorer has object groups, filters, context menus and keyboard navigation. Find searches SQL when the editor has focus and opens the object filter elsewhere. Collapse all closes object filters. Close all is available after queries finish. Arrow keys and Home/End resize Explorer. Double-click the divider to reset.
- The plus button opens an editor for a saved SQL profile, including disconnected PostgreSQL profiles. Query numbering excludes tables and diagrams. Closing a connection closes its table and diagram views. SQL tabs keep drafts until reconnection and open files can still save to their original paths. Profile removal waits for file drafts to save and closes associated SQL files after successful removal.

### Editor and query files

Database, file preview and Markdown code blocks share Syntect highlighting to limit binary size. Statement selection, execution, formatting and completion have separate logic.

- Run executes the selection or statement at the cursor. Whitespace and comments between statements select the preceding statement. Stop cancels a running query. The Run shortcut ignores repeats within 300 ms for an unchanged draft and selection. Data changes require confirmation.
- Completion includes keywords, SQLite objects and built-in templates with linked placeholders navigated by Tab and Shift+Tab. The editor supports find/replace, Format SQL (⌘⌥F), line comments (⌘/), delete line (⌘⇧K), move line (⌥↑/↓), duplicate line (⌥⇧↑/↓) and switching Tab between indentation and focus navigation (⌃⇧M). ⌘Delete and Fn+⌘Delete delete to line boundaries. Keyboard paste enforces 64 KiB after accounting for replaced text. Resize the editor divider by keyboard or double-click for automatic height.
- Each open query tab keeps drafts and results per connection. SQL file tabs retain document contents when switching targets. The Query branch opens and saves SQL files and supports switching between SQLite and PostgreSQL profiles. The snippet library reads both dialects from the profile and follows the active connection.
- **Open in SQL editor** selects a sample SELECT without executing it. Data shows the editor above the grid. Running its default SELECT resets custom sort and filters for either engine. Properties shows DDL, columns, foreign keys, indexes and triggers. SQLite DDL and PostgreSQL view queries are selectable and indicate truncation at 32,768 characters.
- SQL AI can draft or explain queries using the connection dialect and schema metadata selected by the user. Formatting preserves the draft if tokens change.

### Data grid

- Click a row number for selectable, copyable details. ⌘C copies selected text or the focused cell's full value. Keyboard navigation scrolls the active cell into view. Escape or clicking empty space clears cell focus. Down returns to the first cell. Holding Space avoids repeated row toggles. Row numbers stay fixed on horizontal scroll. Tooltips show cell values.
- The keyboard-accessible page size dropdown shows the current choice of 10, 25, 50 or 100 rows. Reload retains the last page while loading and blocks mutations and page changes until ready. Controls persist when result columns stay the same.
- Depending on the result and permissions, the grid supports column sorting and filtering, row selection, cell details and editing, insertion, updates, duplication and deletion. Row forms focus the first required field and return to the first missing field on validation failure. Both engines check changed values against 16,384 UTF-16 units before sending. Oversized values remain in the form with focus on the affected field.
- Copy or export CSV, TSV, JSON or Markdown. Duplicate column labels produce separate JSON column and row arrays to preserve every value. Without selection or page search, local result export includes all loaded rows after sorting and filtering.

### SQLite

- Pemotongan tampilan grid tidak menghalangi edit jika salinan asli baris tersedia (maksimal 16 KiB per baris). Dialog edit memakai nilai lengkap.

- The three-step wizard supports connection testing. Profiles support relocation, renaming and removal. Locate File waits for queries before changing the path. Save & Open reuses an existing canonical path, including legacy profiles storing the path only in target JSON. The Command Palette opens catalogs.
- Profiles pointing at RaKit's internal database hide grid and schema editing, including file aliases detected during catalog loading. SQLite supports creating tables and views, previewing and confirming schema changes and opening ER diagrams for a connection or table. Query files and snippets live in the profile.
- Direct SELECT results with columns traceable to one table use SQLite pagination. Complex results use a read-only grid with in-memory sorting and filtering. For entirely numeric non-NULL values, sorting preserves decimal precision. Reloading an empty later page returns to page one with the same sort and filters. SQL result headers include declared types and source constraints when available, even for empty results.

### PostgreSQL connections and schema

- Enter connection details manually or import a URL, test, save and optionally open. Valid saved profiles appear in the Command Palette and can load schema catalogs over TLS. Edit the name, address, database, user or TLS settings or remove the profile (D31). Changing the target disconnects the current session.
- The prompt accepts a temporary password or an empty value. Connection errors appear in the same prompt for retry. After authentication failure clears a session password, reopening through Explorer or the Palette prompts again. A temporary password becomes reusable only after a successful catalog load for the saved target. It stays in memory while connected. **Remember password** stores a profile- and target-specific password in a local file (D32, D35).
- Collapsible schemas contain Tables and Views groups with counts, independent filters, reload and creation actions. Tables support composite primary keys. Views accept one query. Object branches expose columns, indexes, triggers and links to Data, Properties and the SQL editor.
- Properties displays table and column comments, foreign keys, indexes, triggers and view definitions. Preview SQL and recheck the table version before applying a table rename or adding, renaming or dropping columns. Changes also include comments, column types, defaults and NOT NULL constraints.
- Ordinary column indexes, row triggers and foreign keys can be added, replaced or removed through a transactional preview workflow. Triggers reference existing PostgreSQL trigger functions. Foreign keys can span multiple columns and schemas. Connection and table ER diagrams include these relationships.

### PostgreSQL queries and edits

- Completion offers schemas, tables and columns on the active connection, including top-level table aliases. Unqualified names follow the PostgreSQL search path. Other schemas get qualified suggestions. Statement selection and completion treat dollar-quoted literals and nested comments as single tokens. Reloading the catalog clears cached column metadata for up to 24 tables.
- Run reads from the cursor or selection, displays results and supports rerun. Cancel sends a PostgreSQL cancellation request to the executing session. After confirmation, the editor supports a single INSERT, UPDATE or DELETE without RETURNING and shows the affected row count. If commit confirmation is missing, reload before retrying.
- Regular tables with supported primary keys allow scalar cell and row edits, insertion, duplication and deletion subject to permissions. Loading and writing both check potential trigger, rule and cascade side effects. Writes recheck schema versions. Edit, duplicate and delete also check tuple versions and primary key values to reject stale rows. Multi-row deletion runs in one transaction.
- Table pagination requires all primary key columns to fit the preview. A 512 KiB display budget preserves page size by truncating values and making affected rows read-only. Reloading an empty page returns to the start. A count that finishes within 300 ms supplies the total page count. Navigation remains available without a total.
- Direct single-table SELECT results, including column aliases, support edit, delete and duplicate with the complete supported primary key and appropriate permissions. Duplication copies omitted columns from the source row. Result headers show output types and source constraints when available, including empty results.
- A direct SELECT on a regular table with its full primary key supports server-side paging, sorting and filtering even for read-only users. ORDER BY accepts aliases and unselected source columns. In Data, LIMIT sets page size and OFFSET sets the start. Paging updates the statement still in the editor. In Query, LIMIT and OFFSET bound the browsable result.

### Database validation

Isolated macOS checks covered opening the wizard, choosing a profile in the Command Palette, browsing the catalog and grid, visiting rows 101–125, setting 25 rows per page, opening Properties and ER diagrams, filling the `selg` template with Tab and running it. The compact footer dropdown was checked at the standard test window size. The save file picker used GPUI simulation because macOS automation could not confirm the selection.

Formatting tests cover SELECT with IN and LIMIT/OFFSET, recursive and nested CTEs and PRAGMA. Coverage is limited to tested examples. The page size dropdown and completion popup use GPUI components.

Pengujian Linux dengan profil terisolasi pada 29 Desember 2026 mencakup 49 tes Database dan dua tes tambahan yang masing-masing lulus pada PostgreSQL 16.4, 17.12, dan 18.7 di container sementara.

- Di SQLite, editor GPUI menampilkan hasil `SELECT DISTINCT` tanpa duplikat dalam mode baca saja. Pengurutan dan filter grid pada tab Query bekerja di dalam hasil `LIMIT` dan `OFFSET`. Di tab Data, keduanya tetap mengatur ukuran halaman dan posisi awal.
- Pada PostgreSQL, tes integrasi mengubah baris melalui hasil SELECT dengan urutan kolom kunci gabungan terbalik dan alias, lalu memastikan penghapusan menggunakan versi baris lama ditolak. Simulasi GPUI membuka profil, mengisi dialog kata sandi, menjalankan query, menyalin sel dan mengekspor CSV.
- Di kedua mesin, clipboard dan CSV mempertahankan 600 karakter Unicode. Grid menyimpan hingga 16.384 karakter per sel, dengan batas yang berkurang sesuai jumlah kolom dan anggaran 512 KiB per halaman. Jika nilai yang dipilih terpotong, salin dan ekspor ditolak. Pilih lebih sedikit kolom, kecilkan ukuran halaman atau pecah teks dalam SQL. Ekspor tetap mengikuti baris yang dimuat atau dipilih.
- Formulir koneksi SQLite dan PostgreSQL menampilkan contoh isian tanpa mengisi atau menyimpan contoh tersebut. Contoh URL PostgreSQL diuji melalui impor. Dialog skema, filter, editor baris dan sel, berkas kueri, cuplikan SQL serta SQL AI juga menampilkan petunjuk. Kolom kata sandi tetap tersamarkan.
- Tes TLS menggunakan CA sementara dan sertifikat server untuk `127.0.0.1`. Koneksi berhasil dengan CA yang sesuai. Sertifikat CA rusak, CA yang tidak dipercaya dan nama host yang tidak sesuai ditolak. Simulasi GPUI menguji login, kueri dan ekspor lewat TLS.
- Pemutusan sesi sebelum `COMMIT` membatalkan perubahan. Saat koneksi putus dalam `COMMIT`, aplikasi meminta pengguna memuat ulang data sebelum mencoba lagi. Tes terpisah memutus balasan terenkripsi setelah server menyimpan transaksi. Setelah terhubung kembali, satu baris tersimpan tanpa duplikasi.
- Uji tambahan pada server sementara memverifikasi pembatasan akun baca-saja, pembuatan tabel dan view, serta pratinjau dan penerapan perubahan kolom, indeks, foreign key dan trigger. Pada tabel berisi satu juta baris di SQLite dan PostgreSQL 16.4, halaman terakhir dalam urutan menurun berisi ID 10 sampai 1. Pengujian ini hanya memeriksa hasil.
- Tes GPUI berjalan tanpa jendela desktop nyata. Verifikasi tampilan secara manual di macOS masih terbuka.

## Phase 7 — AI and distribution

| Feature | Status |
| --- | --- |
| OpenAI-compatible API and Codex CLI providers | 🟨 |
| Ask AI, Explain error and command suggestions | 🟨 |
| Notes AI and SQL AI | 🟨 |
| Ad-hoc signed macOS bundle and DMG | 🟨 |
| Distribution signing and notarization | ⬜ |

### Configuration

Choose an OpenAI-compatible API or Codex CLI in **Settings → AI**. The API key lives in the active profile root (D23, D35). For development, set `RAKIT_TERMINAL_AI_URL` to the HTTPS API base URL, including a path such as `/v1` if needed. HTTP is allowed for loopback IPs. Set `RAKIT_TERMINAL_AI_MODEL` to the model name. Optional `RAKIT_TERMINAL_AI_KEY_FILE` points to a regular credential file by absolute path with owner-only read access. Enable `RAKIT_TERMINAL_AI_HINTS=1` and **Autosuggestions** for environment-configured hints when the prompt becomes ready.

### Command suggestions

With **Autosuggestions** enabled, an empty composer can show up to five candidates. Alt+↑/↓ (Option+↑/↓ on macOS) cycles through them. → fills the composer without executing. Typing, moving focus or pressing Escape dismisses suggestions.

1. **Correction.** After exit 127, RaKit looks for one-character errors and adjacent transpositions in the shell catalog and local PATH executables. SSH uses only the remote session catalog. Time and directory size limits bound the search. For other failures, RaKit checks built-in CLI specifications, including nested subcommands. Names in messages such as “Did you mean” must exist in the catalog or specification. Ranking considers CLI suggestions, successful history, error type and QWERTY key distance. Simple arguments survive correction.
2. **Local prediction.** RaKit examines up to 512 recent entries by host. It takes up to 25 pairs matching the starting command, directory and exit status where the next command succeeded in the same directory within ten minutes. At least two qualifying pairs are required. A candidate must account for at least 25% of the sample. Active panes are separate. Stored history lacks session IDs, so older sequences are approximate. Prediction restricts arguments and checks command availability.
3. **AI fallback.** If local suggestions are empty and settings allow, RaKit can request an AI suggestion. It checks executable names in the active shell and filters subcommands unknown to the relevant specification. Correction and local prediction work with AI off.

Automatic suggestions use summaries of up to five recognized commands in the same directory and session, exit codes, previous suggestion summaries, environment markers and fixed result categories. Summaries identify known commands and subcommands. The provider is asked to leave the composer empty when context is weak. RaKit filters `pwd`, `whoami`, generic `ls`, `NONE` and repeated commands or suggestions. Display variants of `git status` count as equivalent, as do `git diff --staged` and `git diff --cached`.

After typing begins, prefix completion skips known failures. ↑ and Ctrl+R still expose full history. Synthetic responses exercised the filters. Live provider suggestion quality remains unverified.

### Questions and context

Start the composer with `?? ` to ask a question. Extra context is off by default. When enabled, the latest available command excerpt can be edited before sending. **Explain error** in a failed block's header or menu also opens excerpt review. Answers appear as copyable Markdown inside the pane with links, images and HTML disabled. Conversation context stays within one directory and session.

Local project excerpts require separate consent and are limited to relevant text files. Codex App Server is reused for temporary threads during the app session. HTTP and Codex transports have local fixtures. End-to-end GPUI workflows with real providers remain untested.

### Distribution

Development and release macOS bundles use `crates/rakit-app/assets/app-icon.icns` for Dock and Finder. Release DMGs use LZMA compression. Release builds abort on panic. See [Linux](#linux) for Debian packaging.

## Out of scope

RaKit intentionally omits HTTP Check, Network Info, Quick Diagnose, Network Monitor, Speedtest, DNS Lookup, the metrics footer and an application sidebar. Browser mode, additional database connectors and a standalone “AI Agent” are also outside scope.
