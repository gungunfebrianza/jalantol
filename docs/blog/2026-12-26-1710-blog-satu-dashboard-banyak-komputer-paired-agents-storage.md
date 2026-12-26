---
title: "Satu Dashboard untuk Banyak Komputer: Paired Agents (Windows + Mac + DGX Spark) dan Hemat Kuota Drive dengan Deduplikasi"
date: 2026-12-26 17:10
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (fitur monitoring terbaru ditandai 🆕)
tags: [tutorial, google-drive, paired-agents, multi-device, storage, deduplikasi, tailscale, dgx-spark, macos, windows]
---

# Satu Dashboard untuk Banyak Komputer: Paired Agents dan Hemat Kuota Drive

Halo teman-teman komunitas! 👋

Kalau kamu cuma punya satu laptop, dashboard Jalantol Drive sudah cukup mudah dipantau. Tapi begitu punya **PC Windows di studio**, **MacBook untuk kerja di jalan**, dan **DGX Spark untuk training model**, muncul tiga kerepotan baru:

1. Harus membuka tiga dashboard terpisah hanya untuk mengecek apakah backup malam semua mesin berhasil.
2. File besar yang sama (misalnya rekaman audio mentah 18 GB atau dataset yang sempat disalin antara Windows dan Mac) ikut di-upload **dua kali** ke Google Drive.
3. Susah melihat folder atau jenis file mana yang paling cepat menghabiskan kuota Google Drive, dan takut salah hapus saat merapikan riwayat lama.

Jalantol menyelesaikan ketiganya lewat **Paired Agents** dan **Storage Manager**. Kamu menunjuk satu mesin sebagai **coordinator** yang melayani satu dashboard terpadu, menghubungkan mesin lain sebagai **satellite** lewat Tailscale (port `7440`), lalu mengelola backup, izin, deduplikasi lintas perangkat, dan pembersihan riwayat dari satu layar.

Yang akan kita bahas:

- Arsitektur **Coordinator vs Satellite**: kenapa file backup **tidak** melewati coordinator, melainkan langsung ke Google Drive.
- Menghubungkan Windows + Mac + DGX Spark lewat **Aplikasi Desktop** maupun **Terminal**, dengan kunci pairing independen (`--individual-keys`).
- Mengatur **izin per perangkat** (`Devices → Permissions`, `--allow`, `--read-only`, dan `Revoke access`) plus lapisan keamanan **Mutual TLS** opsional.
- Menghemat kuota Drive lintas komputer lewat **Reuse verified content** (deduplikasi dengan penanda `.jtref`), **Storage treemap**, dan **Compare matching files**.
- Memantau pertumbuhan kuota & anggaran harian di tab **Analytics**.
- Merapikan riwayat secara aman dalam **dua tahap terpisah**: **Review history** → jeda 24 jam → **Review Drive Trash**.

---

## Daftar isi

1. [Arsitektur: Coordinator, Satellite, dan jalur data](#1-arsitektur-coordinator-satellite-dan-jalur-data)
2. [Yang perlu disiapkan](#2-yang-perlu-disiapkan)
3. [Langkah 1: Buat kunci pairing independen](#3-langkah-1-buat-kunci-pairing-independen)
4. [Langkah 2: Hubungkan ketiga mesin (Desktop & Terminal)](#4-langkah-2-hubungkan-ketiga-mesin-desktop--terminal)
5. [Langkah 3: Atur izin per perangkat dan Mutual TLS](#5-langkah-3-atur-izin-per-perangkat-dan-mutual-tls)
6. [Langkah 4: Hemat kuota dengan Storage Manager dan Deduplikasi](#6-langkah-4-hemat-kuota-dengan-storage-manager-dan-deduplikasi)
7. [Langkah 5: Pantau kuota & trafik harian di tab Analytics](#7-langkah-5-pantau-kuota--trafik-harian-di-tab-analytics)
8. [Langkah 6: Merapikan riwayat tanpa takut salah hapus](#8-langkah-6-merapikan-riwayat-tanpa-takut-salah-hapus)
9. [Monitoring multi-perangkat tanpa membuka dashboard](#9-monitoring-multi-perangkat-tanpa-membuka-dashboard)
10. [Troubleshooting](#10-troubleshooting)
11. [Contekan perintah](#11-contekan-perintah)

---

## 1. Arsitektur: Coordinator, Satellite, dan jalur data

Satu pertanyaan yang sering muncul: *"Kalau Mac dan DGX Spark terhubung ke coordinator di PC Windows, apakah upload 100 GB dari Spark harus lewat PC Windows dulu?"*

**Tidak.** Jalur kontrol dan jalur data dipisahkan:

```mermaid
flowchart LR
    subgraph TAILNET["Jaringan Tailscale (Kontrol · Port 7440)"]
        direction TB
        COORD["PC Windows · studio<br/>(Coordinator + Dashboard)"]
        MAC["MacBook · mac<br/>(Satellite)"]
        SPARK["DGX Spark · spark<br/>(Satellite)"]
        COORD <-- "Status, izin, antrean,<br/>katalog metadata" --> MAC
        COORD <-- "Status, izin, antrean,<br/>katalog metadata" --> SPARK
    end

    DRIVE["Google Drive<br/>My Drive / Jalantol/<br/>studio · mac · spark"]

    COORD -- "Upload & Restore langsung<br/>HTTPS + XChaCha20-Poly1305" --> DRIVE
    MAC -- "Upload & Restore langsung<br/>HTTPS + XChaCha20-Poly1305" --> DRIVE
    SPARK -- "Upload & Restore langsung<br/>HTTPS + XChaCha20-Poly1305" --> DRIVE
```

Cara kerjanya:

- **Coordinator** (`studio`, PC Windows yang paling sering menyala) adalah satu-satunya mesin yang menyajikan dashboard web. Ia mengatur anggaran harian gabungan (*daily budget*), batas kecepatan gabungan, pratinjau, serta kontrol jarak jauh ke satellite.
- **Satellite** (`mac` dan `spark`) menerima perintah hanya dari coordinator yang sudah dikonfigurasi, dengan kunci pairing dan (opsional) sertifikat Mutual TLS.
- **File backup selalu dikirim langsung dari perangkat sumber ke Google Drive** lewat HTTPS, sehingga kecepatan upload DGX Spark tidak terhambat jaringan PC Windows.
- Kalau coordinator mati, satellite yang tidak tersambung tidak akan memulai chunk baru sampai coordinator kembali online — ini mencegah anggaran harian gabungan terlampaui tanpa kontrol.

---

## 2. Yang perlu disiapkan

- **Jalantol 0.8.6** di semua mesin (ikuti panduan [Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md), [Mac](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md), dan [DGX Spark](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md)). **Upgrade semua paired agents secara bersamaan** agar skema katalog dan protokol tetap seragam.
- **Tailscale aktif di semua mesin** dengan akun yang sama. Di artikel ini kita memakai nama Tailscale `studio-pc`, `macbook`, dan `spark` (atau alamat contoh `100.64.0.10`, `100.64.0.11`, `100.64.0.12`).
- **Akun Google dan OAuth Desktop client JSON yang sama** di setiap mesin, dan setiap mesin sudah login sekali dengan `jalantol drive login`.
- **Nama `--device` yang unik dan stabil** di tiap mesin: `studio`, `mac`, dan `spark`.
- **(Disarankan) Kunci backup terenkripsi yang sama** (`JALANTOL_BACKUP_KEY`) di semua mesin kalau kamu ingin deduplikasi dan restore terenkripsi bekerja lintas perangkat. Simpan lewat `jalantol drive keys set backup` (lihat [panduan backup Google Drive](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md)).

> ⚠️ **Jangan pernah membuka port 7440 ke internet publik** lewat *port forwarding* router. Selalu jalankan paired agents lewat Tailscale (`--tailscale`) atau loopback.

---

## 3. Langkah 1: Buat kunci pairing independen

Alih-alih satu kunci bersama untuk semua mesin, pakai **`--individual-keys`** supaya setiap satellite punya rahasia sendiri. Jika satu laptop hilang dan aksesnya dicabut (*Revoke*), kunci mesin lain tetap aman.

Buat **dua kunci acak terpisah** dengan `drive keygen` (simpan di password manager, terpisah dari kunci vault, backup, dan recovery):

```powershell
.\jalantol.exe drive keygen   # -> untuk JALANTOL_PAIR_KEY_mac
.\jalantol.exe drive keygen   # -> untuk JALANTOL_PAIR_KEY_spark
```

Distribusinya seperti ini:

| Mesin | Variabel lingkungan yang diisi |
| --- | --- |
| **Coordinator (`studio`)** | `JALANTOL_PAIR_KEY_mac` = kunci Mac<br/>`JALANTOL_PAIR_KEY_spark` = kunci Spark |
| **Satellite Mac (`mac`)** | `JALANTOL_PAIR_KEY` = kunci Mac |
| **Satellite Spark (`spark`)** | `JALANTOL_PAIR_KEY` = kunci Spark |

Nama di belakang `JALANTOL_PAIR_KEY_` harus **persis sama** dengan nama peer di sebelah kiri tanda `=` (dan `--device` di satellite).

---

## 4. Langkah 2: Hubungkan ketiga mesin (Desktop & Terminal)

### 4.1 Cara cepat di Aplikasi Desktop (Coordinator)

Di PC Windows (`studio`), buka **Jalantol Desktop → tab Drive backup**, perluas bagian **Encryption and paired devices**, lalu isi kolom **Paired agents, separated by commas**:

```text
mac=macbook:7440, spark=spark:7440
```

![Aplikasi Desktop Jalantol tab Drive backup dengan bagian Encryption and paired devices terbuka: kunci backup & recovery tersimpan, kolom Paired agents terisi mac=macbook:7440, spark=spark:7440](images/2026-12-26-satu-dashboard-banyak-komputer/01-desktop-setup-peers.png)

*Isi format `nama_device=host_tailscale:7440`, dipisahkan koma. Biarkan kosong kalau kamu hanya menjalankan satu komputer.*

### 4.2 Cara lewat Terminal (Coordinator + Satellites)

**Di PC Windows (Coordinator):**

```powershell
$env:JALANTOL_PAIR_KEY_mac   = "<kunci-pairing-mac>"
$env:JALANTOL_PAIR_KEY_spark = "<kunci-pairing-spark>"

.\jalantol.exe drive run "D:\Studio" `
  --device studio `
  --restore-dir "D:\Jalantol-Restores" `
  --encrypt --tailscale --individual-keys `
  --peer mac=macbook:7440 `
  --peer spark=spark:7440
```

**Di MacBook (Satellite):**

```bash
export JALANTOL_PAIR_KEY="<kunci-pairing-mac>"
jalantol drive run ~/Studio \
  --device mac \
  --restore-dir ~/Jalantol-Restores \
  --encrypt --tailscale \
  --coordinator studio-pc:7440
```

**Di DGX Spark (Satellite):**

```bash
export JALANTOL_PAIR_KEY="<kunci-pairing-spark>"
jalantol drive run ~/datasets \
  --device spark \
  --restore-dir ~/Jalantol-Restores \
  --encrypt --tailscale \
  --coordinator studio-pc:7440
```

Setelah ketiganya menyala, buka dashboard coordinator lalu pilih tab **Devices**. Ketiga perangkat langsung tampil online di satu tempat:

![Dashboard Jalantol tab Devices: Peer authentication menampilkan Mutual TLS SHA-256, tiga perangkat online (studio · windows, mac · macos, spark · linux) dengan daftar izin masing-masing serta tombol Reconnect, Check Drive copies, Permissions, dan Revoke access](images/2026-12-26-satu-dashboard-banyak-komputer/02-dashboard-devices.png)

*Perhatikan panel kanan **Source devices · 3 online** dan kartu tiap perangkat. Hanya satellite (`mac` dan `spark`) yang punya tombol **Permissions** dan **Revoke access**.*

---

## 5. Langkah 3: Atur izin per perangkat dan Mutual TLS

### 5.1 Batasi hak akses setiap satellite

Tidak semua mesin harus punya izin penuh. Misalnya, `mac` boleh mengelola semua (`browse, upload, restore, admin`), sedangkan `spark` cukup `browse, upload` saja — atau bahkan hanya status (`--read-only`).

Ada **dua lapis kontrol izin** yang saling mengunci:

```mermaid
flowchart LR
    REQ["Permintaan dari Coordinator<br/>(mis. restore / export kit)"] --> G1{"1. Izin di Coordinator<br/>Devices → Permissions"}
    G1 -- "Ditolak / Revoked" --> DENY["❌ Ditolak"]
    G1 -- "Diizinkan" --> G2{"2. Plafon lokal di Satellite<br/>--allow / --read-only"}
    G2 -- "Melebihi plafon" --> DENY
    G2 -- "Sesuai" --> ALLOW["✅ Dijalankan<br/>(+ OS prompt untuk aksi sensitif)"]
```

- **Di dashboard Coordinator (`Devices → Permissions`):** pilih secara independen `browse`, `upload`, `restore`, dan `admin` (pratinjau upload butuh `browse`; ekspor recovery kit butuh `restore` + `admin`; kosongkan semua untuk status saja).
- **Di sisi Satellite (plafon keras):** tambahkan `--allow browse,upload` atau `--allow status` (atau `--read-only`). Bahkan jika coordinator diretas, satellite tetap menolak operasi di luar plafonnya.
- **Jika laptop satellite hilang:** klik **Devices → Revoke access** di coordinator. Coordinator memblokir satellite itu secara permanen. Untuk memasangkannya kembali kelak, ganti kunci pairing dan pakai nama `--device` baru.

### 5.2 Opsional: Mutual TLS antar-agent (`drive identity`)

Tailscale sudah mengenkripsi lalu lintas WireGuard, tapi untuk lingkungan lab/kantor yang ketat, kamu bisa menambah **Mutual TLS (mTLS)** di level aplikasi agar setiap peer saling memverifikasi sertifikat:

```powershell
# Di Coordinator (studio, alamat Tailscale contoh 100.64.0.10):
.\jalantol.exe drive identity "$HOME\Jalantol-TLS" --ip 100.64.0.10
```

```bash
# Di Satellite (spark, alamat Tailscale contoh 100.64.0.11):
jalantol drive identity "$HOME/Jalantol-TLS" --ip 100.64.0.11
```

Lalu tukar file sertifikat publik `.pem` saja (bukan private key!):

- Di coordinator, taruh sertifikat satellite di `Jalantol-TLS/peers/mac.pem` dan `Jalantol-TLS/peers/spark.pem`.
- Di tiap satellite, taruh sertifikat coordinator di `Jalantol-TLS/peers/coordinator.pem`.
- Tambahkan `--tls-dir <folder-Jalantol-TLS>` di perintah `drive run --tailscale` (atau set `JALANTOL_TLS_DIR` untuk Aplikasi Desktop).

Sidik jari sertifikat langsung tampil di kartu **Peer authentication** di tab **Devices** (seperti pada screenshot di bagian 4).

---

## 6. Langkah 4: Hemat kuota dengan Storage Manager dan Deduplikasi

Di tim kecil atau kerja multi-mesin, file besar sering ada di lebih dari satu komputer — misalnya `Audio/Studio.wav` (18 GB) yang disalin dari MacBook ke PC Windows untuk editing akhir.

### 6.1 Nyalakan Reuse verified content

Buka **Settings → Upload settings**, lalu aktifkan **Reuse verified content across paired devices** (butuh konfirmasi Windows Hello / Touch ID / polkit sekali).

```mermaid
flowchart LR
    MAC["MacBook · mac<br/>Audio/Studio.wav (18 GB)<br/>SHA-256: hash4..."] -- "1. Upload sekali" --> OBJ["Objek Drive #rem4<br/>(18 GB terenkripsi)"]
    WIN["PC Windows · studio<br/>Audio/Studio.wav (18 GB)<br/>SHA-256: hash4..."] -- "2. Cek hash ke peers<br/>(cocok + kunci sama)" --> REF["Tulis penanda .jtref<br/>(0 byte data ganda)"]
    REF -. "Merujuk ke" .-> OBJ
```

Yang terjadi saat PC Windows mem-backup `Audio/Studio.wav`:

1. Jalantol mengecek katalog peer (hingga 4 peer paralel) apakah hash file itu sudah terverifikasi di Drive dengan mode/kunci enkripsi yang cocok.
2. Sebelum menerima rujukan, worker memverifikasi ulang objek di Drive.
3. Jalantol menulis file penanda mungil `.jtref` di folder Drive milik `studio` alih-alih meng-upload ulang 18 GB — sehingga `restore-drive` maupun recovery kit tetap bisa memulihkan `Audio/Studio.wav` untuk `studio` maupun `mac` secara mandiri.

### 6.2 Eksplorasi Storage Treemap

Buka tab **Storage** untuk melihat peta ruang seluruh komputer sekaligus:

![Dashboard Jalantol tab Storage: kartu ringkasan Logical size 259 GB, Shared references save 18 GB, Duplicate objects 0 B, Local archive candidates 114 GB; treemap Usage by device menampilkan studio 142 GB, mac 67 GB, spark 50 GB; daftar file dengan tombol Compare 2, Restore, Review archive, serta Reviewed cleanup dengan Review history dan Review Drive Trash](images/2026-12-26-satu-dashboard-banyak-komputer/03-dashboard-storage-treemap.png)

Yang bisa kamu baca dalam sekali lihat:

- **Logical size (`259 GB`)** vs **Shared references save (`18 GB`)**: menunjukkan berapa banyak ruang Drive yang berhasil dihemat dari deduplikasi lintas perangkat.
- **Usage by device / folder / type**: klik chip **Device**, **Folder**, atau **Type** untuk melihat mesin atau jenis file mana yang paling boros ruang, lalu klik kotak treemap-nya untuk memfilter daftar file di bawahnya.
- **Filter cepat:** `Largest`, `Duplicates`, `Older files`, `Checkpoints` (melindungi 3 checkpoint model terbaru seperti `.safetensors` agar tidak ikut disarankan untuk diarsip), `Review`, dan `Archived`.

### 6.3 Bandingkan file identik lintas komputer (`Compare 2`)

Pada baris `Audio/Studio.wav` yang ditandai `Shared object`, klik **Compare 2**:

![Dialog Compare matching files: Same SHA-256 hash4a1b2c3d4e5f menampilkan salinan Audio/Studio.wav di studio / Archive (18 GB) dan mac / Archive (18 GB), keduanya bertanda Same Drive object](images/2026-12-26-satu-dashboard-banyak-komputer/04-dashboard-storage-compare.png)

*Kedua mesin memiliki SHA-256 yang sama dan menunjuk ke `Same Drive object` — 18 GB benar-benar hanya terhitung sekali di Google Drive.*

---

## 7. Langkah 5: Pantau kuota & trafik harian di tab Analytics

Buka tab **Analytics** untuk memantau gambaran makro dari seluruh komputer yang terhubung:

![Dashboard Jalantol tab Analytics: Google account 13.58 TB free · 187 days at recent growth, Projected account usage 30/90 days, grafik Storage history, Today's upload traffic (reserved, acknowledged, retry, unconfirmed), serta retention preview per perangkat (studio, mac, spark)](images/2026-12-26-satu-dashboard-banyak-komputer/05-dashboard-analytics.png)

- **Projected account usage (30 hari / 90 hari):** proyeksi pemakaian kuota berdasarkan sampel harian Google Drive (muncul setelah minimal 2 hari pencatatan).
- **Today's upload traffic:** memisahkan byte yang dipesan (*reserved*), benar-benar diterima Google (*acknowledged*), *retry*, dan *unconfirmed* dari seluruh mesin terhadap anggaran harian gabungan (default **600 GB/hari** dan kecepatan gabungan **40 MB/s**, dapat diubah di **Edit** atau mode **Quiet 2 MB/s**).
- **Retention preview per perangkat:** perkiraan berapa GB versi lama (di luar 3 versi terbaru tiap file) yang bisa dirapikan di `studio`, `mac`, dan `spark` — **hanya pratinjau, tidak ada yang dihapus**.

---

## 8. Langkah 6: Merapikan riwayat tanpa takut salah hapus

Jalantol **tidak pernah menghapus versi backup secara diam-diam**. Pembersihan selalu dipisahkan menjadi **dua tahap review manual**, dengan jeda pengaman **24 jam** di antaranya:

```mermaid
flowchart LR
    A["1. Storage → Review history<br/>(di Coordinator)"] --> B["Pratinjau snapshot & versi<br/>(simpan default: 30 harian,<br/>12 mingguan, 12 bulanan,<br/>+ 3 versi terbaru per file)"]
    B -- "Setujui + OS prompt" --> C["Catatan lokal dihapus<br/>(objek Drive masih utuh)"]
    C -- "Jeda wajib ≥ 24 jam" --> D["2. Storage → Review Drive Trash"]
    D -- "Pratinjau maks. 100 objek<br/>+ verifikasi ulang referensi<br/>(berlaku 5 menit, sekali pakai)" --> E["Pindah ke Google Drive Trash<br/>(bukan hapus permanen · 30 hari)"]
```

Perlindungan bawaannya:

- **Snapshot retention default:** 30 snapshot harian terbaru, 12 mingguan, dan 12 bulanan per folder sumber & tujuan, plus **3 versi terverifikasi terbaru per file** tetap dilindungi.
- **Objek yang masih dirujuk peer lain (`Shared object` / `.jtref`), recovery kit, atau file yang di-pin tidak pernah dimasukkan ke kandidat Drive Trash.**
- **Jalantol tidak pernah mengosongkan Google Drive Trash.** Selama 30 hari, objek masih bisa dikembalikan langsung dari Trash di web Google Drive.

---

## 9. Monitoring multi-perangkat tanpa membuka dashboard

Untuk mesin headless seperti DGX Spark (atau PC studio yang dipantau dari skrip), kamu bisa memeriksa kesehatan masing-masing katalog tanpa membuka browser:

```bash
# 🆕 Kode keluar 6 jika ada upload ditahan, OAuth kadaluarsa, salinan rusak, atau backup macet > 48 jam
jalantol drive status --device spark --check --max-age 48h

# 🆕 Output JSON terstruktur untuk cron, Uptime Kuma, Prometheus, atau bot notifikasi
jalantol drive status --device spark --check --max-age 48h --json
jalantol drive holds --device spark --json
```

Di PC Windows / Mac yang menjalankan Aplikasi Desktop, ikon tray kini juga menampilkan jumlah alert aktif secara langsung (**`Open Jalantol (1 alert)`** dan tooltip tray **`Jalantol Drive · 1 alert`**) bila ada upload yang ditahan Ransomware Guard, token OAuth 7 hari yang kadaluarsa, atau jadwal yang gagal.

---

## 10. Troubleshooting

| Gejala | Penyebab dan solusi |
| --- | --- |
| Satellite tampil **Waiting for device** di tab Devices | Pastikan Tailscale aktif di kedua mesin (`tailscale ping macbook`), firewall mengizinkan port `7440` di jaringan private/tailnet, dan nama di kiri `=` pada `--peer mac=...` persis sama dengan `--device mac`. |
| `Untrusted peer` saat memakai Mutual TLS | Sertifikat `.pem` belum ditaruh di subfolder `peers/` dengan nama yang benar (`peers/mac.pem` di coordinator, `peers/coordinator.pem` di satellite). |
| Deduplikasi tidak menghemat ruang antar komputer | Pastikan **Reuse verified content** aktif di **Settings**, dan kedua mesin memakai **mode enkripsi serta `JALANTOL_BACKUP_KEY` yang sama** (cek sidik jari lewat `jalantol drive keys status`). |
| Tombol **Review history / Review Drive Trash** tidak muncul untuk satellite | Pembersihan riwayat dan Drive Trash dijalankan di **coordinator lokal** untuk katalognya sendiri; satellite dikelola dengan katalog masing-masing. |
| Satellite tidak boleh menjalankan restore dari dashboard | Cek **Devices → Permissions** di coordinator (pastikan `restore` dicentang) dan pastikan satellite tidak dijalankan dengan `--read-only` atau `--allow browse,upload`. |
| Backup berhenti setelah 7 hari (`invalid_grant`) | Aplikasi OAuth Google Cloud masih di mode **Testing**. Jalankan `drive login` lagi di mesin tersebut lalu klik **Devices → Reconnect**, dan pertimbangkan memindahkan status OAuth ke *In production* di Google Cloud Console. |

---

## 11. Contekan perintah

```powershell
# 1. Buat kunci pairing independen (satu per satellite)
.\jalantol.exe drive keygen   # -> JALANTOL_PAIR_KEY_mac
.\jalantol.exe drive keygen   # -> JALANTOL_PAIR_KEY_spark

# 2. Jalankan Coordinator di PC Windows (dengan kunci backup tersimpan di vault)
$env:JALANTOL_PAIR_KEY_mac   = "<kunci-mac>"
$env:JALANTOL_PAIR_KEY_spark = "<kunci-spark>"
.\jalantol.exe drive run "D:\Studio" --device studio --restore-dir "D:\Jalantol-Restores" `
  --encrypt --tailscale --individual-keys `
  --peer mac=macbook:7440 --peer spark=spark:7440
```

```bash
# 3. Jalankan Satellite di MacBook & DGX Spark
export JALANTOL_PAIR_KEY="<kunci-mac>"
jalantol drive run ~/Studio --device mac --restore-dir ~/Jalantol-Restores \
  --encrypt --tailscale --coordinator studio-pc:7440

export JALANTOL_PAIR_KEY="<kunci-spark>"
jalantol drive run ~/datasets --device spark --restore-dir ~/Jalantol-Restores \
  --encrypt --tailscale --allow browse,upload --coordinator studio-pc:7440

# 4. Opsional: buat sertifikat Mutual TLS per mesin
jalantol drive identity "$HOME/Jalantol-TLS" --ip 100.64.0.10

# 5. Monitoring headless (🆕 --max-age dan --json)
jalantol drive status --device spark --check --max-age 48h --json
jalantol drive holds --device spark --json
```

---

Dengan satu dashboard terpadu, kamu tidak lagi menebak-nebak apakah laptop atau DGX Spark masih rutin ter-backup, berapa banyak ruang yang dihemat deduplikasi, atau kapan kuota Drive akan penuh. Mulailah dengan memasangkan dua mesin dulu, uji **Test restore** di masing-masing perangkat, lalu nyalakan **Reuse verified content**. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.6 (dengan fitur monitoring `--max-age` / `--json` dan tray alert yang ditandai 🆕). Semua screenshot diambil dari halaman antarmuka asli Jalantol (`web/drive/setup.html`, `index.html`, `drive.js`, `workspace.js`, `storage.js`) yang dirender lewat `scripts/docs/multi-device-shots.cjs` menggunakan data demo untuk tiga perangkat (`studio`, `mac`, `spark`) tanpa menyentuh akun Google maupun katalog sungguhan. Nama akun `nama@contoh.com`, alamat Tailscale `100.64.0.10`–`100.64.0.12`, sidik jari TLS, dan angka kapasitas di gambar hanya contoh.*
