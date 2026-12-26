---
title: "Cara Download File dari DGX Spark ke Laptop/PC untuk Pemula (Dari Nol: Browser, get, hingga sync)"
date: 2026-12-26 21:45
author: Tim pengembang Jalantol
version: Jalantol 0.8.6
tags: [tutorial, pemula, dgx-spark, download, windows, macos, linux, tailscale, browser, get, sync]
---

# Cara Download File dari DGX Spark ke Laptop/PC untuk Pemula (Dari Nol: Browser, `get`, hingga `sync`)

Halo teman-teman komunitas! 👋

Kalau kamu baru pertama kali memakai **DGX Spark** dan bingung: *"File hasil kerja / dataset / checkpoint saya ada di DGX Spark — gimana cara paling gampang men-download-nya ke laptop/PC ini pakai Jalantol?"*, artikel ini ditulis khusus untuk kamu.

Kamu tidak perlu hapal perintah Linux yang rumit, tidak perlu ribet dengan `scp` yang gagal kalau Wi-Fi putus, dan tidak perlu upload dulu ke Google Drive lalu download ulang. Kita mulai **benar-benar dari nol**, langkah demi langkah, dari sudut pandang pemula:

1. Pahami dulu cara kerjanya dalam 30 detik.
2. Pasang dan jalankan Jalantol di **DGX Spark** (tempat file berada).
3. Pilih **1 dari 3 cara download** di **laptop/PC ini** sesuai kebutuhanmu:
   - **Cara 1 — Lewat Browser** *(paling gampang, tidak perlu install Jalantol di laptop!)*
   - **Cara 2 — Ambil 1 file lewat Terminal (`jalantol get`)** *(file puluhan GB, otomatis lanjut kalau putus)*
   - **Cara 3 — Unduh 1 folder penuh lewat Aplikasi Desktop atau `jalantol sync`** *(ratusan/ribuan file sekaligus)*

---

## Daftar isi

1. [Cara kerja Jalantol dalam 30 detik](#1-cara-kerja-jalantol-dalam-30-detik)
2. [Pilih cara download yang paling cocok untukmu](#2-pilih-cara-download-yang-paling-cocok-untukmu)
3. [Tahap 1: Siapkan DGX Spark (tempat file berada)](#3-tahap-1-siapkan-dgx-spark-tempat-file-berada)
4. [Tahap 2 — Cara 1: Download lewat Browser (tanpa install apa-apa di laptop!)](#4-tahap-2--cara-1-download-lewat-browser-tanpa-install-apa-apa-di-laptop)
5. [Tahap 2 — Cara 2: Download 1 file besar lewat Terminal (`jalantol get`)](#5-tahap-2--cara-2-download-1-file-besar-lewat-terminal-jalantol-get)
6. [Tahap 2 — Cara 3: Download 1 folder sekaligus lewat Aplikasi Desktop atau `jalantol sync`](#6-tahap-2--cara-3-download-1-folder-sekaligus-lewat-aplikasi-desktop-atau-jalantol-sync)
7. [Supaya tidak perlu membuka SSH terus-menerus](#7-supaya-tidak-perlu-membuka-ssh-terus-menerus)
8. [Pertanyaan yang paling sering ditanyakan pemula (FAQ & Troubleshooting)](#8-pertanyaan-yang-paling-sering-ditanyakan-pemula-faq--troubleshooting)
9. [Langkah selanjutnya](#9-langkah-selanjutnya)

---

## 1. Cara kerja Jalantol dalam 30 detik

Bayangkan hubungan antara **DGX Spark** dan **laptop/PC ini** seperti ini:

- **DGX Spark** berperan sebagai **"Host" (yang membuka folder)**: kamu menjalankan satu perintah (`jalantol serve`) untuk memilih **satu folder saja** yang boleh diakses, lalu Jalantol memberi alamat + *access key* rahasia.
- **Tailscale** berperan sebagai **"Jalan tol pribadi"**: jaringan VPN privat yang menghubungkan Spark dan laptopmu secara terenkripsi. Folder kamu **tidak pernah dibuka ke internet publik**.
- **Laptop/PC ini** berperan sebagai **"Client" (yang mengambil file)**: kamu membuka alamat Spark itu di Chrome/Edge, atau memakai aplikasi `jalantol` / `jalantol-desktop` untuk menyalin file langsung ke komputermu.

```mermaid
flowchart LR
    subgraph SPARK["1. Di DGX Spark (sumber file)"]
        F["Folder ~/hasil-spark"] --> S["jalantol serve ~/hasil-spark --tailscale"]
        S --> K["Muncul URL + Access Key<br/>http://100.64.0.10:7433/"]
    end

    subgraph TS["Jalan tol privat (Tailscale)"]
        T["Koneksi terenkripsi langsung<br/>tanpa buka port ke internet"]
    end

    subgraph PC["2. Di Laptop / PC ini (tujuan download)"]
        B["Cara 1: Browser Chrome/Edge<br/>(klik Download / Download ZIP)"]
        G["Cara 2: Terminal<br/>jalantol get (1 file besar)"]
        D["Cara 3: Aplikasi Desktop / sync<br/>(seluruh folder sekaligus)"]
    end

    K --> T
    T --> B
    T --> G
    T --> D
```

> 🔒 **Aman secara default:** Saat kamu menjalankan `jalantol serve` tanpa `--write`, folder di Spark bersifat **Read only** (hanya baca). Laptopmu hanya bisa melihat dan men-download; tidak ada file di Spark yang bisa terhapus atau tertimpa.

---

## 2. Pilih cara download yang paling cocok untukmu

Bingung mau pilih cara yang mana? Ikuti alur singkat ini:

```mermaid
flowchart TD
    Q1{"Berapa file yang mau<br/>kamu download sekarang?"}
    Q1 -- "1 sampai beberapa file<br/>(ingin paling cepat & tanpa install di PC)" --> C1["Cara 1: Lewat Browser<br/>Buka http://100.64.0.10:7433/"]
    Q1 -- "1 file besar (puluhan GB)<br/>ingin resume otomatis & cek SHA-256" --> C2["Cara 2: jalantol get<br/>(Terminal Windows / Mac)"]
    Q1 -- "Seluruh folder / ratusan file<br/>atau mau rutin tiap hari" --> C3["Cara 3: Aplikasi Desktop (Sync a folder)<br/>atau perintah jalantol sync"]
```

| Kriteria | Cara 1: Browser | Cara 2: `jalantol get` | Cara 3: Desktop / `jalantol sync` |
| --- | --- | --- | --- |
| Perlu install Jalantol di laptop/PC ini? | **Tidak perlu** | Ya | Ya |
| Cocok untuk | 1–10 file cepat atau ZIP | 1 file raksasa (model, dataset) | 1 folder penuh / banyak subfolder |
| Lanjut otomatis kalau koneksi putus? | Tergantung browser | **Ya** (otomatis resume `.part`) | **Ya** (otomatis resume + delta) |
| Verifikasi keutuhan file (SHA-256)? | Transfer TCP/TLS | **Ya, otomatis dicek** | **Ya, otomatis dicek** |

---

## 3. Tahap 1: Siapkan DGX Spark (tempat file berada)

Semua cara di atas membutuhkan **Tahap 1** yang sama di DGX Spark. Buka terminal DGX Spark (langsung di monitor Spark atau lewat SSH dari laptopmu).

### 3.1 Pastikan Tailscale aktif di kedua mesin

Di **DGX Spark**, cek apakah Tailscale sudah terpasang dan aktif:

```bash
tailscale ip -4
```

Kalau muncul alamat seperti `100.64.0.10`, catat angka ini (di artikel ini kita pakai contoh `100.64.0.10`). Jika perintah belum ditemukan, pasang Tailscale dulu di Linux mengikuti panduan resmi [tailscale.com/download/linux](https://tailscale.com/download/linux) lalu jalankan `sudo tailscale up`.

Di **laptop/PC ini** (Windows atau Mac), pastikan kamu juga memasang aplikasi Tailscale dan **login dengan akun yang sama** supaya Spark dan laptop berada dalam satu *tailnet* pribadi.

### 3.2 Pasang Jalantol di DGX Spark (ARM64)

DGX Spark memakai prosesor **ARM64** (`aarch64`). Unduh rilis resmi **Jalantol 0.8.6** untuk Linux ARM64, ekstrak, dan pasang ke `/usr/local/bin`:

```bash
curl -fsSLO https://github.com/gungunfebrianza/jalantol/releases/download/v0.8.6/Jalantol-0.8.6-linux-arm64.tar.gz
curl -fsSLO https://github.com/gungunfebrianza/jalantol/releases/download/v0.8.6/Jalantol-0.8.6-linux-arm64.tar.gz.sha256
sha256sum -c Jalantol-0.8.6-linux-arm64.tar.gz.sha256
tar -xzf Jalantol-0.8.6-linux-arm64.tar.gz
sudo install -m 755 jalantol /usr/local/bin/
jalantol --version
```

Hasil yang diharapkan:

```text
Jalantol-0.8.6-linux-arm64.tar.gz: OK
jalantol 0.8.6
```

*(Kalau kamu butuh panduan instalasi Spark yang lebih lengkap termasuk aplikasi desktop di monitor Spark, baca [Panduan Install Jalantol di DGX Spark](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md).)*

### 3.3 Bagikan folder yang berisi file yang mau kamu download

Misalnya file kamu ada di `~/hasil-spark`. Jalankan:

```bash
jalantol serve ~/hasil-spark --tailscale
```

Di layar terminal Spark akan muncul:

```text
Jalantol  |  read only
Folder: /home/nama/hasil-spark
Open: http://100.64.0.10:7433/
Access key: 0123456789abcdef0123456789abcdef0123456789abcdef
Client: jalantol ls 100.64.0.10  |  jalantol sync 100.64.0.10 <folder>
Press Ctrl+C to stop.
```

Perhatikan 2 hal ini:
- **URL:** `http://100.64.0.10:7433/` (pakai IP yang muncul di layar Spark kamu).
- **Access key:** deretan 48 karakter acak. Anggap ini seperti kata sandi sementara — cukup salin ke laptopmu.
- **Biarkan terminal Spark ini tetap terbuka** selama kamu men-download. Kalau sudah selesai, tekan `Ctrl+C` di Spark untuk menutup share.

Sekarang pindah ke **laptop/PC ini**, lalu pilih salah satu dari 3 cara di bawah!

---

## 4. Tahap 2 — Cara 1: Download lewat Browser (tanpa install apa-apa di laptop!)

Ini cara paling ramah pemula. Kamu **tidak perlu** meng-install Jalantol di Windows atau Mac — cukup browser biasa (Chrome, Edge, Safari, atau Firefox).

1. Pastikan **Tailscale** di laptop ini menyala (ikon Tailscale di taskbar/menu bar berstatus *Connected*).
2. Buka browser dan ketik alamat yang muncul di Spark:
   ```text
   http://100.64.0.10:7433/
   ```
3. Halaman **Open shared folder** akan muncul. Tempel (*paste*) **Access key** dari terminal Spark, lalu klik **Connect**.

![Halaman login browser Jalantol meminta Access key untuk membuka folder shared di 100.64.0.10:7433](images/2026-12-26-cara-download-file-dari-dgx-spark/01-browser-login-key.png)

4. Setelah terhubung, kamu langsung melihat isi folder di DGX Spark (statusnya **Read only** di bagian atas).
   - **Download 1 file:** klik ikon panah ke bawah (`↓`) di ujung kanan baris file tersebut.
   - **Buka subfolder:** klik nama folder (misal `sampel-gambar`).
   - **Download beberapa file atau folder sekaligus sebagai ZIP:** centang kotak di sebelah kiri item yang diinginkan, lalu klik tombol hijau **Download ZIP** di bilah atas.
   - **Cari file cepat:** ketik nama file di kolom **Search this folder** (centang *Include subfolders in search* bila ingin mencari hingga ke dalam subfolder).

![Tampilan daftar file hasil-spark di browser Jalantol dengan dua item terpilih dan tombol Download ZIP siap diklik](images/2026-12-26-cara-download-file-dari-dgx-spark/02-browser-download-files.png)

Selesai! File langsung masuk ke folder `Downloads` browser kamu.

---

## 5. Tahap 2 — Cara 2: Download 1 file besar lewat Terminal (`jalantol get`)

Kalau file di Spark sangat besar (misal model `.safetensors` 20 GB atau arsip dataset) dan Wi-Fi sering tidak stabil, download lewat browser kadang gagal di tengah jalan. Memakai **`jalantol get`** jauh lebih tangguh karena:
- Jika koneksi putus di 70%, jalankan ulang perintah yang sama — Jalantol **melanjutkan dari byte terakhir** (tidak mengulang dari 0%).
- Setelah selesai, Jalantol **memeriksa hash SHA-256** untuk memastikan file yang sampai 100% identik dengan aslinya di Spark.

### 5.1 Pasang Jalantol di laptop/PC ini (sekali saja)

- **Windows:** Unduh `Jalantol-0.8.6-windows-x64.zip` dari [GitHub Releases](https://github.com/gungunfebrianza/jalantol/releases/tag/v0.8.6), lalu ekstrak ke folder permanen seperti `C:\Users\<nama>\AppData\Local\Programs\Jalantol`. Lihat langkah rinci di [Panduan Install Jalantol di Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
- **Mac:** Unduh `Jalantol-0.8.6-macos-universal.tar.gz` dan ikuti [Panduan Install Jalantol di Mac](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md).

### 5.2 Simpan access key Spark sekali saja

Buka PowerShell (Windows) atau Terminal (Mac) di folder Jalantol, lalu simpan access key Spark ke penyimpanan kredensial sistem (Windows Credential Manager / macOS Keychain):

```powershell
.\jalantol.exe key save 100.64.0.10
```

Tempel access key dari Spark saat diminta (ketikan tidak muncul di layar — itu normal demi keamanan) lalu tekan `Enter`.

### 5.3 Lihat isi folder Spark lalu download file yang kamu mau

Lihat daftar file di Spark dengan `jalantol ls` (tambahkan `-H` / `--human` bila ingin melihat ukuran yang ramah baca seperti `4.6 MB`):

```powershell
.\jalantol.exe ls 100.64.0.10
```

Output asli Jalantol:

```text
<DIR>  sampel-gambar/
          74  README-eksperimen.txt
     4800000  checkpoint-epoch30.safetensors
      640000  laporan-evaluasi.pdf
          98  metrics.csv
```

Sekarang download satu file saja, misalnya `checkpoint-epoch30.safetensors`, ke folder `D:\Download-Spark` (cukup sebutkan foldernya saja, atau nama file lengkapnya):

```powershell
.\jalantol.exe get 100.64.0.10 checkpoint-epoch30.safetensors D:\Download-Spark
```

Saat berjalan di terminal interaktif, Jalantol menampilkan progres persen, kecepatan transfer, dan sisa waktu. Output saat selesai:

```text
Saved D:\Download-Spark\checkpoint-epoch30.safetensors
```

> 💡 **Tips:**
> - Jika argumen tujuan tidak ditulis (`.\jalantol.exe get 100.64.0.10 checkpoint-epoch30.safetensors`), file disimpan di folder aktif saat ini dengan nama aslinya.
> - `jalantol get` **tidak pernah menimpa file yang sudah ada** di tujuan agar kamu tidak tidak sengaja kehilangan file lama.
> - Untuk mengunduh file di dalam subfolder, tulis jalurnya dengan garis miring `/`, misalnya: `.\jalantol.exe get 100.64.0.10 sampel-gambar/epoch30-grid.png`.

---

## 6. Tahap 2 — Cara 3: Download 1 folder sekaligus lewat Aplikasi Desktop atau `jalantol sync`

Kalau folder di Spark berisi puluhan atau ribuan file (checkpoint, log, gambar), kamu bisa menyalin **seluruh folder beserta subfolder-nya** sekaligus dengan transfer paralel yang cepat.

### 6.1 Lewat Aplikasi Desktop (tanpa terminal — paling nyaman!)

1. Buka **`jalantol-desktop.exe`** (Windows) atau **Jalantol.app** (Mac) yang sudah ada di dalam arsip rilis.
2. Klik tab **Sync a folder** di bagian atas.
3. Isi 3 bagian di layar:
   - **1. Choose the share:** isi **Share address** dengan IP Tailscale Spark (`100.64.0.10`), tempel **Access key** lalu klik **Save key**.
   - **2. Choose a folder here:** klik **Browse** dan pilih folder tujuan di komputermu (misal `D:\Download-Spark`).
   - **3. Choose how:** pilih **`Copy from the share to here`** (salin satu arah dari Spark ke komputer ini — aman, tidak mengubah apa pun di Spark).
4. *(Opsional)* Klik **Preview** dulu untuk mengintip file apa saja yang akan diunduh, lalu klik tombol hijau **Sync now**.

![Tab Sync a folder pada Jalantol Desktop diatur ke Copy from the share to here dari 100.64.0.10 ke D:\Download-Spark dengan hasil 6 file berhasil disalin](images/2026-12-26-cara-download-file-dari-dgx-spark/03-desktop-sync-download.png)

### 6.2 Lewat Terminal (`jalantol sync`)

Kalau kamu lebih suka satu baris perintah (hasilnya sama persis dengan tombol **Sync now** di atas):

```powershell
# Intip rencananya dulu tanpa mengunduh apa pun
.\jalantol.exe sync 100.64.0.10 D:\Download-Spark --dry-run

# Download sungguhan seluruh folder
.\jalantol.exe sync 100.64.0.10 D:\Download-Spark
```

Saat besok ada file baru muncul di Spark, jalankan perintah yang sama lagi — Jalantol otomatis **melewati file yang sudah identik** dan hanya mengunduh file yang baru!

---

## 7. Supaya tidak perlu membuka SSH terus-menerus

Kalau kamu sudah mencoba langkah di atas dan merasa: *"Enak nih, tapi repot kalau setiap mau download harus SSH ke Spark dan jalankan `jalantol serve` lagi (plus access key-nya ganti terus)"*, Jalantol 0.8.6 punya satu perintah sakti di **DGX Spark**:

```bash
jalantol service install ~/hasil-spark
```

Perintah itu otomatis:
- Membuat **access key tetap** (tidak berubah lagi setiap reboot),
- Menyalakan share sebagai service latar belakang (`systemd`) yang otomatis hidup lagi jika Spark restart,
- Menampilkan **Access key** sekali saja untuk kamu simpan di PC (`jalantol key save 100.64.0.10` atau di tab **Sync a folder**).

Detail lengkap tentang service selalu hidup dan jadwal sync otomatis dibahas di [Share DGX Spark yang Selalu Hidup: systemd, Key Tetap, dan Sync Otomatis dari Windows](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).

---

## 8. Pertanyaan yang paling sering ditanyakan pemula (FAQ & Troubleshooting)

**1. Browser tidak bisa membuka `http://100.64.0.10:7433/` (timeout / connection refused)**
- Pastikan **Tailscale aktif di kedua mesin** dengan akun yang sama (cek `tailscale status` di Spark dan PC).
- Pastikan perintah `jalantol serve ... --tailscale` di Spark masih berjalan (belum ditutup).
- Jika di DGX Spark firewall `ufw` aktif, izinkan koneksi dari interface Tailscale saja:
  ```bash
  sudo ufw allow in on tailscale0 to any port 7433 proto tcp
  ```

**2. Muncul error `401 Unauthorized` saat `ls`, `get`, atau `sync`**
- Setiap kali kamu menjalankan `jalantol serve` secara manual, Jalantol membuat **access key acak baru**. Simpan ulang key terbarunya dengan `.\jalantol.exe key save 100.64.0.10`, atau gunakan `jalantol service install` di Spark agar key-nya tetap.

**3. `jalantol get` bilang file tujuan sudah ada**
- `jalantol get` sengaja menolak menimpa file yang sudah ada demi keamanan. Simpan dengan nama baru, atau gunakan `jalantol sync --replace` jika memang ingin memperbarui file yang berubah.

**4. Koneksi terputus di tengah download file 30 GB, apakah harus ulang dari awal?**
- Jika memakai `jalantol get` atau `jalantol sync`, **tidak perlu ulang dari awal**. Jalankan saja perintah yang sama lagi — Jalantol menyimpan progres di file sementara `.part` dan melanjutkan sisanya, lalu memverifikasi SHA-256 saat selesai.

**5. Saya lupa mematikan `jalantol serve` di Spark — apakah orang asing di internet bisa mengakses file saya?**
- **Tidak.** Dengan `--tailscale`, Jalantol hanya mendengarkan alamat privat Tailscale (`100.64.x.x`), bukan internet publik, dan tetap meminta access key 48 karakter. Untuk menutup share kapan saja, tekan `Ctrl+C` di terminal Spark (atau `jalantol service uninstall` bila dipasang sebagai service).

---

## 9. Langkah selanjutnya

Setelah berhasil melakukan download pertamamu dari DGX Spark, kamu bisa lanjut ke panduan berikut sesuai kebutuhan:

- **Sync hasil training skala besar (checkpoint delta, `--replace`, `--max-change`, kirim dataset dari PC ke Spark):** baca [Memindahkan Hasil Training dari DGX Spark ke PC Windows dengan `jalantol sync`](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md).
- **Share Spark tetap menyala 24/7 setelah reboot + sync terjadwal otomatis:** baca [Share DGX Spark yang Selalu Hidup dengan systemd](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).
- **Backup otomatis Spark + laptop ke Google Drive dalam satu dashboard:** baca [Satu Dashboard untuk Banyak Komputer: Paired Agents & Hemat Kuota Drive](2026-12-26-1710-blog-satu-dashboard-banyak-komputer-paired-agents-storage.md).

---

*Ditulis untuk Jalantol 0.8.6. Semua screenshot antarmuka web (`01`–`02`) diambil langsung dari `jalantol serve`, screenshot Desktop (`03`) diambil dari `web/drive/sync.html`, dan output `ls` / `get` berasal dari eksekusi nyata skrip [spark-download-shots.cjs](../../scripts/docs/spark-download-shots.cjs) memakai alamat contoh `100.64.0.10`.*
