---
title: "Panduan Install Jalantol di DGX Spark (Ubuntu ARM64), dari Unduh sampai Aplikasi Desktop"
date: 2026-12-24 23:20
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (catatan build dari source berlaku juga untuk 0.8.5+)
tags: [tutorial, dgx-spark, linux, ubuntu, arm64, instalasi, tailscale, google-drive]
---

# Panduan Install Jalantol di DGX Spark (Ubuntu ARM64), dari Unduh sampai Aplikasi Desktop

Halo teman-teman komunitas! 👋

Di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) kita memasang Jalantol di PC. Sekarang giliran **DGX Spark**. Pertanyaan yang sering muncul: *"Spark itu ARM64. Bisa dipakai nggak? Ada aplikasi desktopnya?"*

Jawabannya bisa, dan ada. Hanya jalurnya dua, jadi saya jelaskan keduanya di artikel ini. Unduh, verifikasi, share, sync, dan build dari source sudah dicoba di DGX Spark sungguhan dengan Ubuntu 24.04. Langkah yang butuh `sudo`, service systemd, dan login Google headless mengikuti dokumentasi proyek.

---

## Daftar isi

1. [Pilih jalur yang mana?](#1-pilih-jalur-yang-mana)
2. [Cek mesin dan siapkan Tailscale](#2-cek-mesin-dan-siapkan-tailscale)
3. [Jalur A: Pakai build siap pakai](#3-jalur-a-pakai-build-siap-pakai)
4. [Tes pertama: bagikan folder](#4-tes-pertama-bagikan-folder)
5. [Jalur B: Bangun dari source, lengkap dengan aplikasi desktop](#5-jalur-b-bangun-dari-source-lengkap-dengan-aplikasi-desktop)
6. [Share tetap hidup setelah reboot](#6-share-tetap-hidup-setelah-reboot)
7. [Backup ke Google Drive](#7-backup-ke-google-drive)
8. [Update dan uninstall](#8-update-dan-uninstall)
9. [Troubleshooting](#9-troubleshooting)

---

## 1. Pilih jalur yang mana?

| | Jalur A: arsip rilis (disarankan) | Jalur B: bangun dari source |
| --- | --- | --- |
| Isi | `jalantol` **dan** `jalantol-desktop` (sejak 0.8.5+) | `jalantol` dan `jalantol-desktop` (commit terbaru) |
| Aplikasi desktop dan menu tray | **Sudah termasuk** di `linux-arm64.tar.gz` | Ada |
| Perlu Rust & paket dev | Tidak | Ya |
| Cocok untuk | Semua pengguna Spark (SSH maupun monitor) | Pengembang atau mencoba fitur sebelum rilis |

> 📝 **Sejak 0.8.5–0.8.6**, arsip rilis `linux-arm64` **sudah berisi `jalantol` dan `jalantol-desktop` sekaligus**, jadi kamu tidak perlu lagi kompilasi dari source hanya untuk mendapatkan aplikasi desktop. Program `jalantol` di arsip yang sama tetap berjalan di Spark headless lewat SSH tanpa desktop.

```mermaid
flowchart TD
    Q{"Mau pakai rilis stabil<br/>atau coba source terbaru?"}
    Q -- "Rilis stabil (disarankan)" --> A["Jalur A<br/>unduh Jalantol-0.8.6-linux-arm64.tar.gz"]
    Q -- "Fitur terbaru / kontribusi" --> B["Jalur B<br/>cargo build dari source"]
    A --> C["jalantol (SSH / systemd / sync / drive)"]
    A --> D["jalantol-desktop (jika pakai monitor)"]
    B --> C
    B --> D
```

---

## 2. Cek mesin dan siapkan Tailscale

```bash
uname -m
lsb_release -ds
tailscale version | head -1
```

![Terminal DGX Spark: uname menampilkan aarch64, Ubuntu 24.04.5 LTS, dan Tailscale 1.106.6](images/2026-12-24-install-jalantol-di-dgx-spark/01-cek-mesin.png)

*`aarch64` berarti kamu butuh build **linux-arm64**, bukan `linux-x64`.*

Kalau Tailscale belum ada:

```bash
curl -fsSL https://tailscale.com/install.sh | sh
sudo tailscale up
tailscale ip -4
```

Perintah terakhir menampilkan alamat Spark di tailnet (diawali `100.`). Di artikel ini saya memakai alamat contoh `100.64.0.10`.

---

## 3. Jalur A: Pakai build siap pakai

Unduh arsip ARM64 beserta file `.sha256`-nya dari [halaman rilis](https://github.com/gungunfebrianza/jalantol/releases/latest):

```bash
cd ~/Downloads
U=https://github.com/gungunfebrianza/jalantol/releases/download/v0.8.6/Jalantol-0.8.6-linux-arm64.tar.gz
curl -LO "$U"
curl -LO "$U.sha256"
```

Periksa dulu, baru ekstrak:

```bash
sha256sum -c Jalantol-0.8.6-linux-arm64.tar.gz.sha256
tar -xzf Jalantol-0.8.6-linux-arm64.tar.gz
cd Jalantol-0.8.6-linux-arm64
./jalantol --version
```

![Terminal: sha256sum menjawab OK, arsip diekstrak berisi Guide, jalantol, org.jalantol.policy, START-HERE.txt, lalu jalantol 0.8.1](images/2026-12-24-install-jalantol-di-dgx-spark/02-unduh-dan-ekstrak.png)

*`OK` berarti file utuh. Di rilis 0.8.6 isi arsipnya juga sudah menyertakan `jalantol-desktop`. Kalau muncul `FAILED`, hapus dan unduh ulang. Tidak perlu `chmod`, karena `.tar.gz` menyimpan izin eksekusi.*

Supaya bisa dipanggil dari folder mana saja (taruh keduanya di folder yang sama kalau memakai aplikasi desktop):

```bash
sudo install -m 755 ./jalantol ./jalantol-desktop /usr/local/bin/
jalantol --version
```

---

## 4. Tes pertama: bagikan folder

```bash
jalantol serve ~/hasil-training --tailscale
```

![Terminal: share read only untuk folder hasil-training dengan alamat dan access key contoh](images/2026-12-24-install-jalantol-di-dgx-spark/04-serve.png)

*Share default-nya **baca saja**, dan access key baru dibuat setiap kali dijalankan. Tambahkan `--write` hanya kalau memang mau menerima unggahan.*

```mermaid
sequenceDiagram
    participant S as DGX Spark
    participant L as Laptop / HP
    S->>S: jalantol serve ~/hasil-training --tailscale
    L->>S: buka http://100.64.0.10:7433/
    S-->>L: halaman minta access key
    L->>S: masukkan key
    S-->>L: daftar file, unduh, ZIP
    Note over S,L: lewat Tailscale yang terenkripsi
```

Buka alamat itu di browser perangkat lain yang satu tailnet, lalu tempel key-nya.

![Halaman browser meminta access key](images/2026-12-24-install-jalantol-di-dgx-spark/07-browser-kunci.png)

![Halaman browser menampilkan folder checkpoints, logs, samples, config.yaml, dan README.txt](images/2026-12-24-install-jalantol-di-dgx-spark/08-browser-file.png)

*Tidak perlu memasang apa pun di perangkat yang mengakses.*

Kalau perangkat lain juga punya Jalantol, lebih enak pakai `ls` dan `sync`:

![Terminal: jalantol ls menampilkan isi share, sync dry-run merencanakan 211 file, lalu sync menyalin 211 file](images/2026-12-24-install-jalantol-di-dgx-spark/05-ls-dan-sync.png)

*Biasakan `--dry-run` dulu. Untuk cerita lengkapnya, baca [sync hasil training ke Windows](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md).*

---

## 5. Jalur B: Bangun dari source, lengkap dengan aplikasi desktop

### 5.1 Pasang kebutuhan build

```bash
sudo apt update
sudo apt install build-essential pkg-config perl git curl \
  libgtk-3-dev libayatana-appindicator3-dev libwebkit2gtk-4.1-dev librsvg2-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source ~/.cargo/env
```

### 5.2 Bangun dua program

```bash
git clone https://github.com/gungunfebrianza/jalantol
cd jalantol
git checkout v0.8.6
cargo build --release --locked --features tray
cargo build --release --locked --manifest-path desktop/Cargo.toml
cp desktop/target/release/jalantol-desktop desktop/org.jalantol.policy target/release/
```

![Terminal: git describe v0.8.2, cargo build selesai, jalantol 0.8.2](images/2026-12-24-install-jalantol-di-dgx-spark/06-build-dari-source.png)

*Waktu di screenshot adalah build ulang. Build pertama jauh lebih lama karena semua dependensi dikompilasi.*

> ⚠️ `jalantol` dan `jalantol-desktop` **harus berada di folder yang sama**. Itulah fungsi baris `cp` terakhir.

### 5.3 Jalankan aplikasi desktop

Dari terminal **di desktop Spark** (bukan lewat SSH biasa):

```bash
./target/release/jalantol-desktop
```

![Aplikasi desktop Jalantol, tab Drive backup: langkah hubungkan Google Drive dan pilih folder](images/2026-12-24-install-jalantol-di-dgx-spark/09-desktop-awal.png)

*Tab **Drive backup**: hubungkan Google, pilih folder sumber dan folder restore.*

![Aplikasi desktop Jalantol, tab Share a folder: pilih folder dan pilih akses](images/2026-12-24-install-jalantol-di-dgx-spark/10-desktop-share.png)

*Tab **Share a folder**: sama dengan `jalantol serve`, tanpa terminal. Centang **Reachable from my Tailscale devices** kalau mau diakses perangkat lain.*

> 💡 **Jendela kosong di GPU NVIDIA?** Itu bug renderer DMA-BUF milik WebKitGTK. Mulai 0.8.0 Jalantol sudah mematikannya otomatis. Di build yang lebih lama, jalankan dengan `WEBKIT_DISABLE_DMABUF_RENDERER=1`.

Ikon tray butuh dukungan AppIndicator di GNOME. Ubuntu desktop sudah menyertakannya.

---

## 6. Share tetap hidup setelah reboot

Untuk Spark yang jarang disentuh, jalankan share sebagai *systemd user service* dengan key tetap.

🆕 Sejak 0.8.5–0.8.6, cukup satu perintah. Key dicetak sekali, `jalantol service status` menampilkan status systemd beserta pengecekan live port (`Listening: yes/no`), dan `jalantol service list` menampilkan semua share service yang terpasang di Spark:

```bash
jalantol service install ~/hasil-training
jalantol service status
jalantol service list
```

Pasang dulu Jalantol ke `/usr/local/bin` (Jalur A langkah terakhir, atau `sudo install target/release/jalantol /usr/local/bin/jalantol` untuk Jalur B), lalu jalankan `service install` dari situ. Service menjalankan file `jalantol` yang kamu pakai saat memasangnya; kalau file itu ada di folder unduhan dan nanti terhapus, share-nya ikut berhenti. Mulai 0.8.5 Jalantol memperingatkan hal ini.

🆕 **Spark yang menarik data dari PC** (0.8.5): Spark juga bisa menjadi pihak yang sync. Simpan key share di PC sekali, lalu jadwalkan:

```bash
jalantol key save 100.64.0.11                 # Spark tanpa keyring: key disimpan di ~/.config/jalantol/keys, hanya bisa dibaca akunmu
jalantol sync 100.64.0.11 ~/datasets --replace --schedule 1h
jalantol sync 100.64.0.11 ~/datasets --schedule-status
```

`--schedule` di Linux memasang *systemd user timer*, yang tetap berjalan setelah reboot dan saat kamu logout (selama linger aktif).

Dengan 0.8.1 atau 0.8.2, buat sendiri:

```bash
mkdir -p ~/.config/jalantol ~/.config/systemd/user
printf 'JALANTOL_TOKEN=%s\n' "$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" > ~/.config/jalantol/share.env
chmod 600 ~/.config/jalantol/share.env

cat > ~/.config/systemd/user/jalantol-share.service <<'UNIT'
[Unit]
Description=Jalantol share
After=network-online.target tailscaled.service

[Service]
EnvironmentFile=%h/.config/jalantol/share.env
ExecStart=/usr/local/bin/jalantol serve %h/hasil-training --tailscale
Restart=on-failure
RestartSec=10

[Install]
WantedBy=default.target
UNIT

systemctl --user enable --now jalantol-share
loginctl enable-linger "$USER"
grep JALANTOL_TOKEN ~/.config/jalantol/share.env
```

`ExecStart` memakai `/usr/local/bin/jalantol`. Kalau kamu memakai Jalur B, pasang dulu dengan `sudo install target/release/jalantol /usr/local/bin/jalantol`.

Penjelasan setiap baris, uji reboot, cara mengganti key, dan sync otomatis dari Windows lewat Task Scheduler ada di [Share DGX Spark yang Selalu Hidup](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).

---

## 7. Backup ke Google Drive

Kamu butuh *OAuth client* bertipe **Desktop app**. Cara membuatnya ada di [panduan Windows, Bagian C](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#12-bagian-c-backup-ke-google-drive-dengan-aplikasi-desktop).

**Dengan aplikasi desktop:** klik **Connect Google Drive**, pilih file JSON, setujui di browser, lalu pilih folder sumber dan folder restore yang **terpisah**.

**Lewat terminal, di desktop yang keyring-nya terbuka:**

```bash
jalantol drive login ~/private/client_secret.json
jalantol drive run ~/Studio --device spark --restore-dir ~/Jalantol-Restores
```

**Spark headless lewat SSH** (tanpa keyring):

1. Buat vault key sekali dengan `jalantol drive keygen`, lalu simpan di password manager.
2. Masukkan key itu lewat variabel lingkungan, **setiap kali** login maupun run:

```bash
read -rs -p 'Vault key: ' JALANTOL_VAULT_KEY; echo
export JALANTOL_VAULT_KEY
jalantol drive login ~/private/client_secret.json --no-browser
```

3. Lihat port di bagian `redirect_uri` pada URL yang dicetak. Di laptop, teruskan port itu, lalu buka URL-nya di browser laptop dalam lima menit:

```bash
ssh -N -L 127.0.0.1:PORT:127.0.0.1:PORT nama@100.64.0.10
```

Pasang juga polkit policy sekali, supaya operasi sensitif bisa meminta otorisasi (perlu sesi desktop aktif):

```bash
sudo install -m 0644 org.jalantol.policy /usr/share/polkit-1/actions/org.jalantol.policy
```

Sebelum memakai enkripsi dan jadwal, baca [backup dan restore setelah laptop hilang](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md). Untuk memantau backup Spark lewat SSH/cron tanpa membuka dashboard, gunakan:

```bash
jalantol drive status --device spark --check --max-age 48h --json   # 🆕 kode keluar 6 jika ada hold/error/macet > 48 jam
```

---

## 8. Update dan uninstall

**Cek versi terbaru (🆕):** jalankan `jalantol update` untuk melihat versi rilis terbaru di GitHub beserta tautan arsip `linux-arm64.tar.gz` dan `.sha256`-nya.

**Update:** hentikan share dan agent yang sedang jalan. Kalau sudah memakai Drive, ekspor **recovery kit** dulu. Lalu ulangi Jalur A dengan versi baru, atau di Jalur B:

```bash
git fetch --tags
git checkout vX.Y.Z
# ulangi tiga perintah di bagian 5.2 (dua cargo build dan satu cp)
```

**Uninstall:**

```bash
systemctl --user disable --now jalantol-share 2>/dev/null
rm -f ~/.config/systemd/user/jalantol-share.service
sudo rm -f /usr/local/bin/jalantol /usr/share/polkit-1/actions/org.jalantol.policy
```

Data Drive lokal ada di `~/.local/share/.jalantol`. Hapus hanya kalau kamu yakin tidak membutuhkan katalognya lagi.

---

## 9. Troubleshooting

| Gejala | Penyebab dan solusi |
| --- | --- |
| `cannot execute binary file` | Salah arsip. Di Spark pakai `linux-arm64`. |
| Build gagal dengan `webkit2gtk-4.1 was not found` | Paket di bagian 5.1 belum lengkap. |
| Perangkat lain tidak bisa membuka alamatnya | Pastikan memakai `--tailscale`. Kalau `ufw` aktif: `sudo ufw allow in on tailscale0 to any port 7433 proto tcp`. |
| `401 Unauthorized` | Key lama. Setiap share baru punya key baru, kecuali memakai key tetap seperti di bagian 6. |
| Aplikasi desktop tidak muncul lewat SSH | Butuh sesi desktop. Pakai `jalantol` di terminal saja. |

---

Sekarang Spark kamu sudah bisa berbagi hasil training ke perangkat mana pun di tailnet. Kalau ada langkah yang membingungkan, kabari kami lewat Issues. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Diperbarui untuk Jalantol 0.8.6 (sejak 0.8.5 arsip rilis `linux-arm64` sudah menyertakan `jalantol-desktop`). Screenshot awal diambil di DGX Spark menggunakan arsip 0.8.1 dan source 0.8.2; alur perintah dan tampilannya tetap konsisten di 0.8.6. Share dan sync demo dijalankan dari Spark ke dirinya sendiri lewat `127.0.0.1`, dengan data acak; alamat, folder, dan key di screenshot terminal diganti dengan contoh. Karena lewat loopback, angka kecepatan transfer **bukan** kecepatan jaringan. Screenshot browser masih menampilkan `127.0.0.1`. Screenshot desktop diambil di layar virtual dengan profil kosong. Perintah yang memerlukan `sudo`, pemasangan paket, service systemd, dan login Google headless mengikuti dokumentasi proyek.*
