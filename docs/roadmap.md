# Roadmap

Cakupan saat ini mencakup Terminal, SSH/SFTP, Network Tools, System Monitor, menu bar, Notes, Database, dan AI. Hampir semuanya masih 🟨 di [fitur](features.md) karena verifikasinya belum lengkap.

## Sisa pekerjaan

1. **Validasi.** Jalankan tiap baris 🟨 dari jalur normal aplikasi. Prioritasnya IME (termasuk CJK) dan Option as Meta, Quake, notifikasi dan alur agent, SSH di luar loopback (password, MFA, ProxyJump), PostgreSQL dengan server sungguhan, dan provider AI sungguhan.
2. **Tutup batasan yang diketahui** di [fitur](features.md), atau catat sebagai keputusan bila diterima.
3. **Rapikan UI** yang belum memakai komponen bersama ([desain](design.md); daftarnya di `AGENTS.md`).
4. **Ukur performa** pada build release ([benchmark](benchmark.md)).
5. **Distribusi:** penandatanganan dan notarization. Saat ini tanda tangan masih ad-hoc.
