# Roadmap

Urutan di bawah dipakai untuk porting. Tes dan benchmark dijalankan setelah fitur dipindahkan sesuai [D13](decisions.md#d13-porting-fitur-didahulukan). Cakupan dan status ada di [inventaris fitur](features.md).

## Fase 0: Fondasi dan satu pane

Tujuannya membuktikan risiko terbesar dengan kode sesedikit mungkin.

1. Workspace Cargo, toolchain terkunci, lint, CI lokal lewat `make check`.
2. `DataDir` dengan penjaga dan tesnya.
3. Sesi PTY dan integrasi shell dipindahkan dari RaKit bersama tesnya.
4. Satu jendela dengan satu pane: output, input langsung, resize, scroll, seleksi.
5. Percobaan scrollback padat ([D3](decisions.md)).
6. Ukuran binary: buang aset dan fitur GPUI Kit yang tidak dipakai.
7. Fixture output dan alat ukur untuk [benchmark](benchmark.md).

**Selesai bila:**

- `zsh`, `vim`, `less`, `htop`, dan Claude Code bisa dipakai dari jendela aplikasi.
- IME berjalan: dead key, aksen, dan satu input method CJK, dengan posisi kandidat yang benar.
- Menutup jendela saat proses anak berjalan tidak meninggalkan proses yatim.
- 9 grid × 120 kolom × 20.000 baris memakai ≤ 150 MB, dengan reflow, seleksi, dan pencarian tetap benar.
- Latensi tombol ke piksel satu pane ≤ RaKit + 2 ms.

Bila validasi IME atau latensi gagal karena GPUI, tinjau kembali [D1](decisions.md).

## Fase 1: Terminal inti

Tab, split, composer, command block, tema, shortcut, dan pemulihan layout, dengan rupa dari [desain](design.md).

**Selesai bila** semua baris Fase 1 di inventaris ✅ dan aplikasi bisa dipakai kerja satu hari penuh.

## Fase 2 sampai 7

| Fase | Isi | Risiko yang dibuktikan lebih dulu |
| --- | --- | --- |
| 2 | Terminal lengkap | Drag pane antar-tab, Quake dengan IME |
| 3 | SSH dan SFTP | Askpass dari binary yang sama, reconnect |
| 4 | Network Tools, System Monitor, menu bar | Popup menu bar tanpa API GPUI |
| 5 | Notes | Live Preview dan edit tabel; KaTeX dan Mermaid tanpa WebView |
| 6 | Database | Grid besar dengan edit; satu konektor tuntas sebelum yang lain |
| 7 | AI dan cutover | Impor data, notarization, jalan kembali ke RaKit |

## Validasi sebelum rilis

Setelah porting, uji paritas lewat jalur normal aplikasi. Bandingkan dengan RaKit pada 6 tab, 4 split, dan output panjang. Catat footprint, latensi, dan scroll di [benchmark](benchmark.md). Rilis menunggu hasil lulus.

Belum ada perkiraan waktu. Ukuran pekerjaan baru bisa diperkirakan setelah Fase 0 menunjukkan seberapa banyak kode lama yang benar-benar terpakai.
