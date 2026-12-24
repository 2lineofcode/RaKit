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
| Notifikasi command panjang dan Codex, lampiran gambar agent | terminal/README | 🟨 |
| Terminal Background (81 motif, foto), opacity, blur, ligatur, thin strokes | settings | 🟨 |
| Settings lengkap, 100 tema, impor/ekspor tema, bahasa Inggris/Indonesia | settings | 🟨 |

### Belum dipindahkan di Fase 1 dan 2

Status 🟨 berarti kode sudah ada dan lolos kompilasi, tetapi UI belum diverifikasi dan tes lama belum dipindahkan.

- Bahasa Indonesia: seluruh UI native masih berbahasa Inggris. Dikerjakan untuk seluruh aplikasi sekaligus.
- Quake: window yang sama dipindah dan diubah ukurannya, belum menutupi fullscreen Space aplikasi lain; animasi hanya Off dan Slide.
- Terminal Background: motif digambar diam, belum beranimasi.
- History hanya mencatat command dari composer saat selesai, tanpa impor `HISTFILE`; pencarian masih substring (bukan fuzzy), satu baris per entri, tanpa popup detail (exit code, durasi, direktori).
- Block: filter hanya aktif di satu block; jarak di dalam block mendekati saja karena daftar memakai tinggi baris seragam; Command Timeline masih overlay di pane, bukan di sidebar Explorer.
- Find: di command yang sedang berjalan hanya bisa melompat antar hasil, tanpa hitungan.
- Settings: picker tema belum punya Customize; Fade dan Genie tersimpan tetapi Quake menganimasikannya sebagai Slide; Smart Select dan pilihan Option kiri/kanan tersimpan tetapi belum dibaca pane; UI font size, bahasa, menu bar/Dock, font Notes, Network Tools, dan AI belum ada.
- Git memakai toolbar ringkas dari RaKit lama. History memiliki pilihan kolom pencarian dalam satu dropdown; Pull Requests memakai dropdown status dan tampilan penuh saat daftar kosong. Changes memakai tampilan pohon secara default dan file baru tampil dengan nomor baris. Tab dapat diganti dengan tombol panah saat bilah tab fokus. Daftar commit di History, Branches, dan Stashes meminta halaman berikutnya saat digulir mendekati akhir. Menu commit masih memakai satu commit; pemilihan banyak commit atau branch, navigasi keyboard dalam daftar, rebase, squash, fixup, dan compare masih terbuka.
- Command Palette: skor fuzzy lebih sederhana; grup SSH, Notes, dan Database belum ada.
- Output block: seleksi belum bisa lintas pane, teks output tidak di-reflow melebar lebih dari baris logis 8 KiB; command yang sedang berjalan masih memakai grid terminal.
- Composer: shortcut Ctrl+R dan Ctrl+Space belum membaca override; saran inline hanya baris pertama; mode Ask AI, saran AI, Alt+., dan animasi composer muncul lagi belum ada.
- Explorer: drop dari Finder ke folder menyalin file ke situ (tambahan native, tidak ada di RaKit lama); preview belum bisa dibuka dengan Enter dari hasil ⌘F.
- Completion: lexer lebih sederhana dari RaKit (tanpa heredoc), tanpa host SSH.
- Preview file: tanpa lipat kode (fold shell) dan dimensi gambar; warna sintaks memakai tema bawaan komponen, bukan warna `--preview-*` RaKit; Markdown tanpa KaTeX dan diagram.
- Tab: yang bergerak saat drag hanya label bayangan, tanpa auto-scroll; tab belum bisa difokus lewat keyboard; menutup preview dengan perubahan lewat tutup tab belum ditanyakan.

## Fase 3: SSH

| Fitur | Acuan | Status |
| --- | --- | --- |
| Vault host, Keychain, askpass, urutan host | ssh/README | 🟨 |
| Terminal SSH, integrasi Bash/Zsh, SSH manual, reconnect | ssh/README | 🟨 |
| History, completion, Explorer, Git, dan lampiran gambar lewat SSH | ssh/README, terminal/README | ⬜ |
| Port forwarding loopback | ssh/README | ⬜ |
| SFTP dua panel, antrean, remote ke remote | ssh/sftp | ⬜ |

- Vault SSH dibuka lewat ⌥3, menu workspace, atau Command Palette. Daftar host dibaca sesuai urutan tersimpan dari SQLite RaKit. Memilih host membuka tab OpenSSH interaktif; split membuka sesi terpisah ke endpoint yang sama. Autentikasi memakai agen atau kunci OpenSSH, atau prompt interaktif. Form host, pengurutan ulang, Keychain, askpass, reconnect, dan integrasi composer SSH belum dipindahkan. Layout lokal terakhir dipertahankan selama pane SSH terbuka.

## Fase 4: Network Tools, System Monitor, menu bar

| Fitur | Acuan | Status |
| --- | --- | --- |
| Ping dan riwayat insiden | network-tools/ping-history | ⬜ |
| Traceroute, Port Scan, IP Scanner, Local Ports | network-tools/ | ⬜ |
| System Monitor: metrik, pohon proses, aksi proses | system-monitor | ⬜ |
| Menu bar: popup, latency, network speed | settings | ⬜ |

## Fase 5: Notes

| Fitur | Acuan | Status |
| --- | --- | --- |
| Explorer folder, CRUD, trash, impor, search | notes | ⬜ |
| Editor Source, autosave, konflik disk | notes | ⬜ |
| Live Preview termasuk edit tabel di tempat | notes | ⬜ |
| Reading view: GFM, HTML terfilter, sorotan kode, KaTeX, Mermaid | notes | ⬜ |

## Fase 6: Database

| Fitur | Acuan | Status |
| --- | --- | --- |
| Vault koneksi, impor URL, katalog, struktur, diagram | database | ⬜ |
| Editor SQL: highlight, completion, format, snippet, file query | database | ⬜ |
| Grid data: virtual, edit, tambah, hapus, ekspor | database | ⬜ |
| SQLite, PostgreSQL, MySQL/MariaDB | database | ⬜ |
| Turunan SQL: CockroachDB, TiDB, YugabyteDB, TimescaleDB, Redshift | database | ⬜ |
| MSSQL, Oracle, Db2, Firebird, ClickHouse, BigQuery | database | ⬜ |
| MongoDB, Redis/Valkey, Cassandra/ScyllaDB, Elasticsearch/OpenSearch, Neo4j, InfluxDB, Qdrant, Chroma | database | ⬜ |

## Fase 7: AI dan cutover

| Fitur | Acuan | Status |
| --- | --- | --- |
| Provider OpenAI-compatible dan Codex CLI | settings | ⬜ |
| Tanya AI, Jelaskan error, saran command | terminal/README | ⬜ |
| AI Catatan dan AI SQL | notes, database | ⬜ |
| Impor data, bundle, penandatanganan, pengganti RaKit | [data](data.md) | ⬜ |

## Di luar scope

Fitur yang sudah dihapus dari RaKit tidak dihidupkan lagi: HTTP Check, Network Info, Quick Diagnose, Network Monitor, Speedtest, DNS Lookup, footer metrik, sidebar aplikasi. Rencana mode browser, konektor database yang belum ada, dan "AI Agent" di TODO lama juga bukan bagian dari paritas.
