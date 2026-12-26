---
title: "Memindahkan Hasil Training dari DGX Spark ke PC Windows dengan jalantol sync"
date: 2026-12-24 18:28
author: Tim pengembang Jalantol
version: Jalantol 0.8.6
tags: [tutorial, dgx-spark, windows, linux, sync, tailscale, machine-learning]
---

# Memindahkan Hasil Training dari DGX Spark ke PC Windows dengan `jalantol sync`

Halo lagi, teman-teman komunitas! 👋

Di [panduan sebelumnya](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) kita sudah memasang Jalantol di Windows dan membagikan folder ke HP lewat browser. Kali ini kita naik satu level, ke skenario yang paling sering saya alami sendiri:

> Model di-training semalaman di **DGX Spark**. Paginya saya ingin membuka checkpoint, log, dan sampel gambarnya di **PC Windows**, untuk dianalisis, dipresentasikan, atau sekadar dicadangkan.

Caranya selama ini? Flashdisk, `scp` yang harus diulang dari awal kalau putus, atau upload ke cloud lalu download lagi. Semuanya lambat dan merepotkan, apalagi kalau checkpoint-nya ratusan MB dan log-nya ribuan file kecil.

Dengan Jalantol, alurnya jadi begini: **Spark membagikan folder, Windows menjalankan satu perintah `sync` (atau satu klik di aplikasi desktop).** Ribuan file kecil ditransfer paralel (hingga 32 file sekaligus, baik saat mengunduh maupun mengirim). Transfer yang putus bisa dilanjutkan. Checkpoint yang berubah sedikit cukup dikirim bagian yang berubah saja. Semua lewat koneksi Tailscale yang terenkripsi, tanpa membuka port ke internet.

Semua output di artikel ini **asli**, hasil menjalankan rilis resmi **Jalantol 0.8.6**. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

> 🐣 **Baru pertama kali mau download file dari DGX Spark?** Kalau kamu cuma ingin download 1–5 file lewat **browser** (tanpa perlu install Jalantol di laptop) atau mengambil 1 file besar lewat `jalantol get` dari nol, mulai dulu dari panduan pemula: **[Cara Download File dari DGX Spark ke Laptop/PC untuk Pemula (Dari Nol: Browser, `get`, hingga `sync`)](2026-12-26-2145-blog-cara-download-file-dari-dgx-spark-untuk-pemula.md)**. Artikel ini melanjutkan ke skenario sinkronisasi seluruh folder hasil training, delta checkpoint, dan jadwal otomatis.

---

## Daftar isi

1. [Gambaran besarnya](#1-gambaran-besarnya)
2. [Yang perlu disiapkan](#2-yang-perlu-disiapkan)
3. [Langkah 1: Pastikan Spark dan PC saling terhubung lewat Tailscale](#3-langkah-1-pastikan-spark-dan-pc-saling-terhubung-lewat-tailscale)
4. [Langkah 2: Pasang Jalantol di DGX Spark](#4-langkah-2-pasang-jalantol-di-dgx-spark)
5. [Langkah 3: Bagikan folder hasil training dari Spark](#5-langkah-3-bagikan-folder-hasil-training-dari-spark)
6. [Langkah 4: Simpan atau masukkan access key di Windows dengan aman](#6-langkah-4-simpan-atau-masukkan-access-key-di-windows-dengan-aman)
7. [Langkah 5: Intip isi share dari Windows](#7-langkah-5-intip-isi-share-dari-windows)
8. [Langkah 6: Lihat rencananya dulu dengan `--dry-run`](#8-langkah-6-lihat-rencananya-dulu-dengan---dry-run)
9. [Langkah 7: Sync sungguhan](#9-langkah-7-sync-sungguhan)
10. [Saat training menghasilkan checkpoint baru (`--replace`, delta, dan `--max-change`)](#10-saat-training-menghasilkan-checkpoint-baru---replace-delta-dan---max-change)
11. [Kalau koneksi putus di tengah jalan](#11-kalau-koneksi-putus-di-tengah-jalan)
12. [Sync otomatis setiap jam (terminal atau aplikasi desktop)](#12-sync-otomatis-setiap-jam-terminal-atau-aplikasi-desktop)
13. [Arah sebaliknya: kirim dataset dari Windows ke Spark](#13-arah-sebaliknya-kirim-dataset-dari-windows-ke-spark)
14. [Bonus: sync dua arah](#14-bonus-sync-dua-arah)
15. [Troubleshooting dan kode keluar](#15-troubleshooting-dan-kode-keluar)
16. [Contekan perintah](#16-contekan-perintah)

---

## 1. Gambaran besarnya

Ada dua peran di sini:

- **Host** adalah mesin yang **membagikan** folder dengan `jalantol serve` (atau `jalantol service install`). Di artikel ini host-nya DGX Spark.
- **Client** adalah mesin yang **mengambil** isi folder itu dengan `jalantol sync` (atau tab **Sync a folder** di aplikasi desktop). Di artikel ini client-nya PC Windows.

```mermaid
flowchart LR
    A["DGX Spark<br/>jalantol serve ~/hasil-training --tailscale"] -- "Tailscale (terenkripsi)" --> B["PC Windows<br/>jalantol sync 100.64.0.10 D:\Dari-Spark"]
```

Beberapa sifat `sync` yang perlu kamu pegang sejak awal:

- **Yang disalin adalah seluruh folder yang dibagikan**, termasuk subfolder. Mau menyalin sebagian saja? Bagikan subfolder itu sebagai share sendiri.
- **Default-nya aman.** Sync hanya **menambah** file yang belum ada. File yang berbeda di PC tidak ditimpa (kecuali kamu minta dengan `--replace`), dan file tambahan di PC tidak dihapus.
- **Penghapusan tidak pernah ikut disalin** pada mode satu arah. Menghapus file di Spark tidak akan menghapus salinannya di PC.
- **Folder tujuan tetap bersih.** Sejak 0.8.5, cache hash, riwayat sync, dan lock disimpan di folder data Jalantol (`%LOCALAPPDATA%\.jalantol`), bukan di dalam `D:\Dari-Spark`. Jadi hasil sync tidak terkotori file tersembunyi milik Jalantol.
- **Setiap file diperiksa dengan SHA-256** sebelum dipasang di tempatnya. File yang rusak di jalan tidak akan pernah muncul sebagai file "jadi".

---

## 2. Yang perlu disiapkan

- **PC Windows dengan Jalantol 0.8.6.** Kalau belum, ikuti [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) sampai langkah cek versi. Contoh di artikel ini dijalankan dari folder `C:\Users\nama\AppData\Local\Programs\Jalantol`. Kalau kamu sudah menambahkan Jalantol ke PATH, cukup ketik `jalantol` tanpa `.\` dan `.exe`.
- **DGX Spark** (atau mesin Ubuntu ARM64 lain) yang bisa kamu akses lewat terminal, langsung atau lewat SSH.
- **Tailscale di kedua mesin**, login dengan akun yang sama (satu *tailnet*). Cara memasangnya di Windows ada di [panduan sebelumnya, bagian 11.2](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#112-pasang-tailscale). Di Spark, ikuti petunjuk Linux di situs resmi Tailscale.
- **Ruang disk di PC** yang cukup untuk seluruh folder yang akan kamu salin, plus sedikit cadangan untuk file sementara saat transfer.

---

## 3. Langkah 1: Pastikan Spark dan PC saling terhubung lewat Tailscale

Di **Spark**, cari tahu alamat Tailscale-nya:

```bash
tailscale ip -4
```

Hasilnya satu alamat yang diawali `100.`. Di artikel ini saya memakai alamat contoh **`100.64.0.10`**. Ganti dengan alamat Spark kamu sendiri di setiap perintah.

Lalu di **PowerShell Windows**, pastikan PC bisa menjangkau Spark:

```powershell
tailscale ping 100.64.0.10
```

Kalau muncul balasan `pong from ...`, jalurnya sudah tersambung. Kalau tidak, cek bahwa kedua mesin login di tailnet yang sama dan sedang online.

> 💡 **Pakai nama, bukan angka?** Bisa. Kalau Tailscale CLI terpasang di PC (biasanya ikut terpasang bersama aplikasi Tailscale Windows), `.\jalantol.exe devices` menampilkan daftar perangkat di tailnet-mu. Kamu bisa memakai nama perangkat itu, misalnya `spark-dgx`, sebagai pengganti `100.64.0.10`. Mulai 0.8.5, riwayat sync juga mengikuti identitas share, bukan alamatnya — jadi hari ini pakai `spark-dgx` dan besok pakai `100.64.0.10` tetap dianggap share yang sama. Supaya mudah diikuti, artikel ini tetap memakai alamat IP contoh `100.64.0.10`.

---

## 4. Langkah 2: Pasang Jalantol di DGX Spark

Spark memakai prosesor ARM64 dan Ubuntu (DGX OS), jadi butuh arsip rilis Linux ARM64, bukan ZIP Windows. Untuk panduan langkah demi langkah yang lebih lengkap (termasuk aplikasi desktop di Spark), baca [Panduan Install Jalantol di DGX Spark](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md).

### 4.1 Cara A: Unduh rilis siap pakai (paling cepat)

Di **Spark**, unduh arsip `Jalantol-0.8.6-linux-arm64.tar.gz` beserta file `.sha256`-nya dari halaman rilis resmi, verifikasi, lalu pasang ke `/usr/local/bin`:

```bash
cd ~/Downloads
U=https://github.com/gungunfebrianza/jalantol/releases/download/v0.8.6/Jalantol-0.8.6-linux-arm64.tar.gz
curl -LO "$U"
curl -LO "$U.sha256"
sha256sum -c Jalantol-0.8.6-linux-arm64.tar.gz.sha256
tar -xzf Jalantol-0.8.6-linux-arm64.tar.gz
sudo install -m 755 Jalantol-0.8.6-linux-arm64/jalantol /usr/local/bin/jalantol
jalantol --version
```

`sha256sum -c` harus menjawab `OK` (untuk 0.8.6, nilainya `362aecc0d24b01cb4ad86fcf49aace30d4da17939ee7f948926a85851fe1382e`). Arsip `.tar.gz` menyimpan izin eksekusi, jadi tidak perlu `chmod`. Di dalamnya juga ada `jalantol-desktop` kalau kamu memakai layar Spark, `START-HERE.txt`, dan panduan Drive — tetapi biner `jalantol` sendiri tetap *headless*, sehingga jalan mulus di sesi SSH tanpa GTK.

### 4.2 Cara B: Bangun dari source (opsional)

Kalau kamu ingin membangun sendiri di Spark, pasang Rust stable lewat [rustup](https://rustup.rs), lalu alat build C, `make`, dan Perl:

```bash
sudo apt install build-essential perl
cargo install --git https://github.com/gungunfebrianza/jalantol --tag v0.8.6 --locked
jalantol --version
```

Kalau Spark ini hanya akan dipakai untuk **berbagi dan sync** (tanpa backup Google Drive), tambahkan `--no-default-features`. Build-nya lebih kecil dan jauh lebih cepat dikompilasi, karena SQLCipher dan OpenSSL untuk fitur Drive tidak ikut dibangun.

Apa pun caranya, pastikan `jalantol --version` menampilkan `jalantol 0.8.6` (sebaiknya versi yang sama di kedua mesin supaya fitur paralel 32-file dan format terbaru sama-sama aktif).

---

## 5. Langkah 3: Bagikan folder hasil training dari Spark

Misalkan hasil training ada di `~/hasil-training`:

```text
hasil-training/
├── README.txt
├── config.yaml
├── checkpoints/   (model-step-8000.safetensors, model-step-12000.safetensors)
├── logs/          (2.000-an file JSON kecil, satu per langkah logging)
└── samples/       (24 sampel gambar PNG)
```

### 5.1 Jalankan di dalam `tmux`

Kalau kamu masuk ke Spark lewat SSH, share akan ikut berhenti begitu SSH ditutup. Supaya tetap jalan, jalankan di dalam `tmux`:

```bash
sudo apt install tmux        # sekali saja, kalau belum ada
tmux new -s jalantol
```

### 5.2 Mulai share

Di dalam sesi `tmux` itu:

```bash
jalantol serve ~/hasil-training --tailscale
```

Outputnya kira-kira seperti ini (alamat dan key di bawah hanya contoh):

```text
Jalantol  |  read only
Folder: /home/nama/hasil-training
Open: http://100.64.0.10:7433/
Access key: e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934c
Press Ctrl+C to stop.
```

Perhatikan tiga hal:

- **`read only`**: PC hanya bisa membaca. Untuk menyalin dari Spark ke PC, itu sudah cukup dan paling aman.
- **`--tailscale`** membuat share hanya mendengarkan di alamat Tailscale Spark, bukan di Wi-Fi atau LAN biasa.
- **Access key** dibuat acak setiap kali share dimulai. Salin key itu, karena PC akan memintanya. Kirim lewat jalur yang aman, dan jangan ditempel di chat grup.

Sekarang lepaskan diri dari `tmux` tanpa menghentikan share: tekan **Ctrl+B**, lepaskan, lalu tekan **D**. SSH boleh ditutup. Untuk kembali melihat share-nya nanti: `tmux attach -t jalantol`. Untuk menghentikan share: kembali ke sesi itu lalu tekan **Ctrl+C**.

> 🔥 **Firewall di Spark.** Kalau kamu mengaktifkan `ufw`, izinkan port Jalantol hanya dari antarmuka Tailscale:
> ```bash
> sudo ufw allow in on tailscale0 to any port 7433 proto tcp
> ```
> Jangan pernah meneruskan (*forward*) port ini ke internet.

> 💡 **Malas menyalakan `tmux` lagi setiap Spark reboot?** Kamu bisa langsung memakai `jalantol service install ~/hasil-training` supaya share otomatis menyala saat boot dengan key tetap. Pembahasan lengkapnya ada di [Share DGX Spark yang Selalu Hidup](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).

---

## 6. Langkah 4: Simpan atau masukkan access key di Windows dengan aman

Setiap perintah `jalantol` di PC butuh access key dari Spark. Ada tiga cara memberikannya — pilih yang sesuai kebutuhanmu.

**Cara 1, paling nyaman untuk pemakaian berulang (disarankan):** simpan key sekali di **Windows Credential Manager** dengan `key save`:

```powershell
.\jalantol.exe key save 100.64.0.10
```

Jalantol menanyakan `Access key (input hidden):` (yang kamu tempel tidak terlihat di layar), langsung mengujinya ke Spark, lalu menyimpannya terenkripsi di Windows Credential Manager. Semua perintah `ls`, `get`, `send`, dan `sync` otomatis memakainya — termasuk sync terjadwal (`--schedule`) dan aplikasi desktop. Cek dengan `.\jalantol.exe key status 100.64.0.10`, dan hapus nanti dengan `.\jalantol.exe key forget 100.64.0.10`.

**Cara 2, untuk satu sesi PowerShell saja (tanpa menyimpan ke Windows):** simpan key di variabel lingkungan `JALANTOL_TOKEN` sementara, tanpa terlihat di layar dan tanpa tersimpan di riwayat perintah:

```powershell
$k = Read-Host "Access key" -AsSecureString
$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', $k).Password
Remove-Variable k
```

Tempel key saat diminta (yang muncul hanya bintang-bintang), lalu tekan Enter. Setelah selesai, hapus lagi:

```powershell
Remove-Item Env:JALANTOL_TOKEN
```

**Cara 3, sekali jalan:** langsung jalankan perintah `ls` atau `sync` tanpa menyetel apa pun. Jalantol akan menanyakan `Access key (input hidden):` untuk perintah itu saja.

> ⚠️ Jangan pernah mengetik key langsung di perintah seperti `$env:JALANTOL_TOKEN = "e3b0..."`. Perintah semacam itu tersimpan di riwayat PowerShell (`PSReadLine`) dan bisa dibaca orang lain yang memakai akun Windows-mu.

Key yang valid terdiri dari 32 sampai 128 huruf atau angka ASCII. Kalau salah tempel (kosong atau terpotong), Jalantol menolaknya dengan pesan `Error: use an access key of 32–128 ASCII letters and digits`.

---

## 7. Langkah 5: Intip isi share dari Windows

Sebelum menyalin apa pun, lihat dulu isinya:

```powershell
.\jalantol.exe ls 100.64.0.10
.\jalantol.exe ls 100.64.0.10 checkpoints
```

![Output jalantol ls: folder checkpoints, logs, samples, file README.txt dan config.yaml, lalu isi folder checkpoints dengan dua file safetensors](images/2026-12-24-sync-dgx-spark-ke-windows/01-ls-isi-share.png)

*Folder ditandai `<DIR>`. Angka di depan file adalah ukurannya dalam byte (`83886080` byte = 80 MiB / 83,9 MB, `25165824` byte = 24 MiB / 25,2 MB).*

Lebih suka melihat dengan mata? Buka `http://100.64.0.10:7433/` (alamat dari baris `Open:`) di browser PC, lalu tempel key-nya. Tampilannya sama seperti di [panduan sebelumnya, bagian 10.3](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#103-buka-di-browser). Kamu bisa mencari file, mengunduh satu per satu, atau mencentang beberapa lalu mengunduhnya sebagai ZIP. Untuk folder besar dengan ribuan file, `sync` jauh lebih cocok. Kita lanjut ke sana.

---

## 8. Langkah 6: Lihat rencananya dulu dengan `--dry-run`

Biasakan selalu melihat rencana sebelum menyalin. `--dry-run` hanya mencetak apa yang **akan** dilakukan, tanpa menulis satu file pun:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --dry-run | Select-Object -Last 6
```

`Select-Object -Last 6` hanya untuk memotong tampilan supaya pendek. Tanpa itu, kamu akan melihat satu baris per file.

![Output sync --dry-run di Jalantol 0.8.6: baris ADD samples/sample-xx.png (150.0 kB) dan ringkasan Plan: 2029 to copy, 0 identical, 0 skipped](images/2026-12-24-sync-dgx-spark-ke-windows/02-sync-dry-run.png)

*Setiap baris `ADD` adalah file yang belum ada di PC beserta ukurannya yang mudah dibaca (`150.0 kB`). Baris terakhir merangkum rencananya: `Plan: 2029 to copy, 0 identical, 0 skipped`.*

Folder tujuan `D:\Dari-Spark` boleh belum ada. Jalantol akan membuatnya saat sync sungguhan.

---

## 9. Langkah 7: Sync sungguhan

Hapus `--dry-run`, dan biarkan Jalantol bekerja:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark
```

![Sync pertama menyalin 2029 file dengan baris Transferred 112.7 MB in 3.8 s (29.4 MB/s) dan Sync: 2029 copied, lalu sync kedua: Sync: 0 copied, 2029 identical, 0 skipped](images/2026-12-24-sync-dgx-spark-ke-windows/03-sync-pertama.png)

*Sync pertama menyalin semuanya: 2.029 file (112,7 MB dalam 3,8 detik). Sync kedua langsung selesai: 0 disalin, 2.029 identik.*

Beberapa hal yang terjadi di balik layar:

- **Ribuan file kecil diunduh paralel.** Jalantol mengunduh sampai **32 file kecil** (di bawah 256 KiB) sekaligus, dan sampai 4 file besar sekaligus. Di pengujian pengembang di DGX Spark sungguhan, 3.000 file kecil turun dari 9,1 detik menjadi 1,5 detik dibanding versi lama.
- **Kemajuan dan ringkasan transfer.** Pada transfer besar, Jalantol mencetak kemajuan berkala (misalnya `... 1447 of 2030 files done, 59.6 kB transferred`), dan menutup setiap putaran dengan `Transferred ... in ... (MB/s)` serta `Sync: ... copied, ... identical, ... skipped`.
- **Setiap file diverifikasi SHA-256** dan ditulis dulu ke file sementara di sebelah tujuan. Baru setelah cocok, file dipasang dengan nama aslinya (dengan izin file normal OS, dan file yang ditimpa mempertahankan izin aslinya).
- **Satu file gagal tidak menghentikan yang lain.** File yang gagal dilaporkan, perintah keluar dengan error, dan file itu dicoba lagi pada sync berikutnya.
- **Sync kedua super cepat dan folder tujuan tetap bersih.** Jalantol menyimpan cache hash dan lock di folder data Jalantol (`%LOCALAPPDATA%\.jalantol`), bukan di dalam `D:\Dari-Spark`. File yang tidak berubah tidak dibaca ulang, dan Jalantol membandingkan hash per folder sehingga subfolder yang identik langsung dilewati utuh.

> 💡 **Mau output ringkas (satu baris per putaran)?** Tambahkan `--quiet`. File yang disalin tidak dicetak satu per satu, tetapi ringkasan `Sync:`, file yang dilewati (`SKIP`), konflik, dan error tetap tampil.

---

## 10. Saat training menghasilkan checkpoint baru (`--replace`, delta, dan `--max-change`)

Training jalan terus. Di Spark, checkpoint `model-step-12000.safetensors` ditimpa versi baru, dan muncul file log baru `step-02002.json`. Jalankan sync seperti biasa:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark
```

Log baru akan disalin (`ADD`), tetapi checkpoint yang berubah **dilewati**: `SKIP changed`. Jalantol juga mengingatkan `Use --replace to update changed files from the source.` Inilah sifat default yang aman tadi: file di PC yang berbeda tidak pernah ditimpa diam-diam.

Kalau kamu memang ingin PC selalu mengikuti versi terbaru dari Spark, tambahkan `--replace`:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace
```

![Sync biasa melewati checkpoint yang berubah (SKIP changed). Dengan --replace, checkpoint 83.9 MB di-UPDATE dan baris DELTA menunjukkan 77273810 dari 83886080 byte dipakai ulang, hanya mengirim 6.6 MB](images/2026-12-24-sync-dgx-spark-ke-windows/04-sync-replace-delta.png)

*Perhatikan baris `DELTA`: dari 83.886.080 byte (83,9 MB), sebanyak **77.273.810 byte dipakai ulang** dari salinan lama di PC. Yang benar-benar dikirim lewat jaringan hanya **6,6 MB**.*

Ini fitur favorit saya untuk checkpoint. Untuk file **8 MiB ke atas** yang berubah, Jalantol memotong file menjadi potongan berdasarkan isinya (*content-defined chunks* / FastCDC), lalu hanya mengirim potongan yang berbeda. Hasil akhirnya tetap diverifikasi SHA-256 utuh.

### Pengaman `--max-change` saat memakai `--replace`

`--replace` menimpa file di PC yang berbeda dari Spark, **bahkan kalau file di PC lebih baru**. Nah, bayangkan skrip training di Spark mengalami bug dan menimpa atau merusak hampir seluruh isi `~/hasil-training` (atau Spark terkena ransomware). Tanpa pengaman, `--replace` akan langsung menimpa salinan sehat di PC-mu!

Tambahkan **`--max-change PERCENT`** (misalnya `--max-change 50`) sebagai rem darurat:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50
```

![Output sync --replace --max-change 50 berhenti sebelum menulis apa pun saat 1200 dari 2030 file (59%) akan ditimpa, dengan Kode keluar: 5](images/2026-12-24-sync-dgx-spark-ke-windows/07-sync-max-change.png)

*Saat lebih dari 50% file di folder tujuan akan ditimpa sekaligus (di contoh: 1.200 dari 2.030 file = 59%), Jalantol **berhenti sebelum menulis satu byte pun** dan keluar dengan kode `5`.*

Kalau perubahan massal itu memang disengaja (misalnya kamu sengaja menjalankan ulang seluruh eksperimen dari awal), periksa dulu dengan `--dry-run`, lalu jalankan sekali tanpa `--max-change`.

> ⚠️ Kalau kamu mengedit file hasil sync di PC, misalnya `config.yaml`, salin dulu ke folder lain sebelum memakai `--replace`, atau gunakan `--replace --dry-run` dulu untuk memeriksa baris `UPDATE`.

---

## 11. Kalau koneksi putus di tengah jalan

Wi-Fi putus, laptop tertidur, atau kamu tidak sengaja menekan Ctrl+C saat checkpoint besar baru setengah jalan? **Jalankan saja perintah yang sama lagi.**

File **4 MiB ke atas** yang terputus disimpan sebagai file sementara `.jalantol-*.part` di folder tujuan. Sync berikutnya melanjutkan dari bagian yang sudah ada dan mencetak baris seperti:

```text
RESUME  checkpoints/model-step-12000.safetensors  (41943040 of 83886080 bytes kept)
```

Bagian yang sudah turun tidak diunduh ulang, dan file yang sudah selesai sebelumnya tidak disentuh lagi karena hash-nya sudah cocok.

File `.part` disimpan sampai **seminggu**, jadi transfer yang tertunda semalaman atau selama akhir pekan masih bisa dilanjutkan. Jangan menghapusnya manual saat sync masih akan dilanjutkan.

Kalau kamu ingin membatasi durasi satu putaran sync (misalnya supaya tidak memakan bandwidth sepanjang hari kerja), ada opsi `--max-time 2h`: begitu waktunya habis, Jalantol menyelesaikan file yang sedang berjalan, menyimpan cache hash, dan keluar dengan kode `4`; sync berikutnya langsung melanjutkan sisanya.

---

## 12. Sync otomatis setiap jam (terminal atau aplikasi desktop)

Ada tiga cara menjalankan sync berulang tanpa mengetik ulang setiap pagi.

### 12.1 Cara terminal sementara: `--every`

Minta Jalantol mengulang sendiri di satu jendela PowerShell:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50 --every 3600
```

`--every 3600` artinya: selesai satu putaran, tunggu 3.600 detik (1 jam), lalu sync lagi, terus sampai kamu menekan **Ctrl+C**. Biarkan jendela PowerShell itu terbuka (boleh diminimalkan).

Setiap putaran diberi jam supaya mudah dibaca saat kamu kembali ke jendela itu:

```text
[2026-12-26 02:25:14] Sync started
Sync: 0 copied, 2030 identical, 0 skipped
Next sync at 03:25:14
```

Kalau satu putaran gagal (misalnya Spark sedang reboot), Jalantol mencoba lagi **30 detik kemudian**, lalu jedanya berlipat dua setiap kali gagal lagi (paling lama 15 menit, atau sepanjang jeda normal kalau lebih lama). Jadi sync per jam langsung menyusul beberapa menit setelah Spark selesai boot. Pengecualiannya: kalau Spark menolak key (`401 Unauthorized`, kode `3`), Jalantol langsung berhenti dan memintamu memperbarui key.

Satu folder hanya boleh dipakai satu sync pada satu waktu. Kalau kamu tidak sengaja menjalankan sync kedua ke folder yang sama, yang kedua langsung berhenti dengan pesan:

```text
Error: another Jalantol sync is already running for D:\Dari-Spark
```

### 12.2 Cara terminal permanen: `--schedule`

Supaya sync tetap jalan otomatis lewat **Windows Task Scheduler** meskipun jendela PowerShell ditutup atau PC restart (cukup setelah `key save` di Langkah 4):

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50 --schedule 1h
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --schedule-status
```

Task-nya berjalan tersembunyi selama kamu login, mencatat log ringkas (`--quiet`), otomatis membawa `--max-change 50`, dan mengejar sync yang terlewat saat PC bangun dari sleep.

> 🆕 Ingin share di Spark juga menyala otomatis saat boot dengan key tetap, lengkap dengan penjelasan systemd, Credential Manager, dan membaca log jadwal? Baca kelanjutannya di [Share DGX Spark yang Selalu Hidup](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).

### 12.3 Tanpa terminal: tab *Sync a folder* di aplikasi desktop

Lebih suka klik daripada PowerShell? Buka `jalantol-desktop.exe` dan pilih tab **Sync a folder**:

<p align="center">
  <img src="images/2026-12-24-sync-dgx-spark-ke-windows/08-desktop-sync-spark.png" width="85%" alt="Tab Sync a folder di aplikasi desktop Windows dikonfigurasi untuk 100.64.0.10 ke D:\Dari-Spark, mode Copy from the share to here, Replace files that differ, Sync every hour in the background, dan hasil delta sync">
</p>

*Tab **Sync a folder** di aplikasi desktop Windows. Pilih **Copy from the share to here**, centang **Replace files that differ**, lalu klik **Preview** atau **Sync now**. Centang **Sync every hour in the background** untuk menjadwalkannya di Task Scheduler dengan satu klik.*

---

## 13. Arah sebaliknya: kirim dataset dari Windows ke Spark

Sekarang kebalikannya: kamu menyiapkan dataset (foto berlabel) di PC dan ingin mengirimnya ke Spark untuk training. Ada dua hal yang berubah.

**Pertama, share di Spark harus bisa ditulis.** Buat folder khusus untuk menerima kiriman, dan bagikan dengan `--write`. Pakai port lain supaya tidak bentrok dengan share hasil training yang masih berjalan:

```bash
mkdir -p ~/datasets
jalantol serve ~/datasets --tailscale --write --port 7434
```

Share ini punya **access key sendiri**, berbeda dari share di port 7433. Simpan key baru itu di PC (perhatikan port `:7434`):

```powershell
.\jalantol.exe key save 100.64.0.10:7434
```

**Kedua, di PC tambahkan `--push`** untuk membalik arah, dan sebutkan port-nya setelah alamat:

```powershell
.\jalantol.exe sync 100.64.0.10:7434 D:\Dataset --push --dry-run
.\jalantol.exe sync 100.64.0.10:7434 D:\Dataset --push
```

![Sync --push mengirim 41 file (foto-001 sampai foto-040.jpg dan labels.csv) ke share Spark di port 7434, dengan Transferred 3.2 MB in 0.1 s (39.4 MB/s) dan Sync: 41 copied](images/2026-12-24-sync-dgx-spark-ke-windows/05-sync-push.png)

*Isi `D:\Dataset`, 40 foto dan `labels.csv`, terkirim ke `~/datasets` di Spark (3,2 MB dalam 0,1 detik).*

Keuntungan besar untuk dataset ML: saat kedua mesin memakai Jalantol 0.8.5+, `--push` mengunggah hingga **32 file kecil secara paralel** (bukan lagi 4 seperti versi lama), sehingga mengirim puluhan ribu gambar kecil dan file label terasa jauh lebih cepat. Untuk memperbarui file dataset yang sudah berubah di PC, tambahkan `--replace` (dan sebaiknya `--max-change 50` sebagai pengaman).

> 🔐 **Izin tulis berlaku untuk seluruh folder yang dibagikan.** Siapa pun yang memegang key share `--write` bisa menambah file dan, lewat sync, menimpa file di folder itu. Karena itu bagikan folder penerima khusus seperti `~/datasets`, **jangan** home folder atau folder hasil training. Hentikan share tulis begitu kirimannya selesai.

---

## 14. Bonus: sync dua arah

Kalau kamu dan Spark sama-sama mengedit isi satu folder, misalnya skrip eksperimen, ada `--two-way`. Bagikan folder itu sebagai share tulis tersendiri di Spark:

```bash
jalantol serve ~/eksperimen --tailscale --write --port 7435
```

Lalu di PC, setelah `key save 100.64.0.10:7435`:

```powershell
.\jalantol.exe sync 100.64.0.10:7435 D:\Eksperimen --two-way --dry-run
.\jalantol.exe sync 100.64.0.10:7435 D:\Eksperimen --two-way --max-change 30 --every 300
```

Mode ini mengingat versi terakhir yang disepakati kedua sisi. Edit di satu sisi menggantikan salinan yang tidak berubah di sisi lain. Kalau kedua sisi mengedit file yang sama secara berbeda, Jalantol melaporkan **konflik**, membiarkan kedua versi apa adanya, dan keluar dengan kode `7`. Kamu bisa memilih satu versi dengan `--keep-local PATH` atau `--keep-remote PATH`, dan memakai `--delete` kalau ingin penghapusan ikut disinkronkan (file yang terhapus dipindahkan ke `.jalantol-trash` selama 30 hari, bisa dipulihkan dengan `jalantol trash restore`).

Contoh lengkapnya — termasuk konflik, `--keep-local`, `--delete`, dan `jalantol trash` — ada di [Sync Dua Arah Mac dan Windows](2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md).

Untuk memindahkan hasil training dari Spark ke PC, `sync` biasa satu arah (dengan `--replace` dan `--max-change`) sudah paling tepat dan paling sederhana.

---

## 15. Troubleshooting dan kode keluar

![Dua pesan error di Jalantol 0.8.6: 401 Unauthorized: Invalid access key lengkap dengan saran jalantol service install dan jalantol key save, serta read-only share. Restart with --write to upload](images/2026-12-24-sync-dgx-spark-ke-windows/06-error-kunci-dan-read-only.png)

*Dua error yang paling sering muncul: key salah (lengkap dengan petunjuk perbaikan permanennya), dan mencoba `--push` ke share yang hanya bisa dibaca.*

### Masalah yang sering muncul

| Pesan | Artinya | Solusi |
| --- | --- | --- |
| `Error: 401 Unauthorized: Invalid access key` (kode `3`) | Key tidak cocok dengan share yang sedang berjalan. | Ambil key terbaru dari terminal Spark (`tmux attach -t jalantol`), lalu perbarui dengan `key save`. Pastikan juga port-nya benar (`7433` dan `7434` punya key berbeda). Supaya key tidak berubah setelah Spark restart, pakai `jalantol service install` ([panduan always-on](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md)). |
| `Error: read-only share. Restart with --write to upload` | Kamu memakai `--push` atau `--two-way` ke share tanpa `--write`. | Jalankan share penerima dengan `--write`, seperti di [bagian 13](#13-arah-sebaliknya-kirim-dataset-dari-windows-ke-spark). |
| `Error: nothing is listening at 100.64.0.10:7433` (kode `2`) | Alamatnya terjangkau, tetapi tidak ada share di port itu. | Cek bahwa `jalantol serve` masih berjalan di Spark dan port-nya benar. Kalau baris `Open:` di Spark menampilkan `127.0.0.1`, kamu lupa `--tailscale`. |
| `Error: could not reach 100.64.0.10:7433. Check that the host is awake…` (kode `2`) | PC tidak bisa menjangkau Spark sama sekali. | Jalankan `tailscale ping 100.64.0.10`. Cek bahwa Spark menyala, Tailscale tersambung di kedua mesin, dan `ufw` di Spark mengizinkan port 7433 di `tailscale0`. |
| `Error: stopped before writing anything: ... more than --max-change` (kode `5`) | Lebih banyak file dari batas `--max-change` yang akan ditimpa sekaligus. | Jalankan `--dry-run` dan periksa beberapa file sumber. Kalau memang disengaja, jalankan sekali tanpa `--max-change`. |
| `Error: use an access key of 32–128 ASCII letters and digits` | Key kosong atau terpotong saat ditempel. | Salin ulang key dengan lengkap, tanpa spasi di awal atau akhir. |
| `Error: another Jalantol sync is already running for ...` | Masih ada sync lain (misalnya `--every` atau Task Scheduler) yang memakai folder yang sama. | Tunggu sync itu selesai, atau hentikan salah satunya. |
| `SKIP changed ...` | File di PC berbeda dari Spark, dan default-nya tidak ditimpa. | Tambahkan `--replace` kalau memang ingin mengikuti versi Spark. |

### Ringkasan kode keluar (`$LASTEXITCODE`)

Berguna kalau kamu membungkus `jalantol sync` di dalam script:

| Kode | Artinya |
| --- | --- |
| `0` | Berhasil. |
| `1` | Error umum lainnya (misalnya folder tidak ditemukan, izin file, disk penuh). |
| `2` | Host tidak bisa dihubungi (Spark mati, reboot, Tailscale putus, atau share belum jalan). |
| `3` | Access key ditolak (`401 Unauthorized`). |
| `4` | Dihentikan oleh `--max-time` (putaran berikutnya akan melanjutkan). |
| `5` | Dihentikan oleh `--max-change` sebelum menulis apa pun. |
| `7` | Ada konflik pada `--two-way` yang perlu kamu pilih versinya. |

Kalau ada file di Spark yang tidak ikut tersalin, ingat bahwa Jalantol sengaja melewati nama yang diawali titik (misalnya `.cache` atau `.git`), symlink, dan file khusus. Folder kosong juga tidak dibuat ulang di PC.

---

## 16. Contekan perintah

**Di DGX Spark:**

```bash
tailscale ip -4                                            # alamat Tailscale Spark
tmux new -s jalantol                                       # sesi yang tetap hidup setelah SSH ditutup
jalantol serve ~/hasil-training --tailscale                # share baca saja (port 7433)
jalantol serve ~/datasets --tailscale --write --port 7434  # share penerima kiriman
# Atau share permanen yang hidup otomatis saat boot:
jalantol service install ~/hasil-training
```

**Di PowerShell Windows:**

```powershell
# Simpan key sekali di Windows Credential Manager (aman, tidak terlihat)
.\jalantol.exe key save 100.64.0.10

.\jalantol.exe ls 100.64.0.10                                                       # lihat isi share
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --dry-run                             # rencana saja
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark                                       # tambah file baru
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50             # ikuti versi baru (aman)
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50 --every 3600  # ulang tiap jam
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50 --schedule 1h # terjadwal di latar belakang

# Kirim dataset ke Spark (port 7434, butuh --write di Spark)
.\jalantol.exe key save 100.64.0.10:7434
.\jalantol.exe sync 100.64.0.10:7434 D:\Dataset --push
```

---

Sekarang hasil training semalaman bisa langsung kamu buka di PC pagi harinya, cukup dengan satu perintah — atau bahkan sudah siap di `D:\Dari-Spark` sebelum kamu membuka laptop. Kalau artikel ini membantu, bagikan ke teman satu lab. Kalau ada langkah yang membingungkan, kabari kami supaya bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.6. Semua screenshot terminal (`01`–`07`) berisi output asli dari perintah yang dijalankan sungguhan dengan build rilis resmi Windows 0.8.6 dari GitHub. Supaya alamat Tailscale dan key sungguhan tidak tersebar, share "Spark" untuk screenshot dijalankan dengan build yang sama di `127.0.0.1`, berisi data demo (checkpoint acak 80 MiB dan 24 MiB, 2.001 log JSON, dan 24 gambar PNG), dengan access key contoh; alamat ditampilkan sebagai `100.64.0.10` dan folder kerja sebagai `D:\Dari-Spark` dan `D:\Dataset`. Screenshot desktop (`08`) adalah halaman `web/drive/sync.html` versi 0.8.6 dengan hasil delta sync yang sama. Dibuat dengan `scripts/docs/spark-sync-shots.cjs`. Output di sisi Spark (Linux) mengikuti format yang dicetak program yang sama, dan angka 9,1 menjadi 1,5 detik berasal dari pengujian pengembang di DGX Spark sungguhan.*
