---
title: "Memindahkan Hasil Training dari DGX Spark ke PC Windows dengan jalantol sync"
date: 2026-12-24 18:28
author: Tim pengembang Jalantol
version: Jalantol 0.8.0
tags: [tutorial, dgx-spark, windows, linux, sync, tailscale, machine-learning]
---

# Memindahkan Hasil Training dari DGX Spark ke PC Windows dengan `jalantol sync`

Halo lagi, teman-teman komunitas! 👋

Di [panduan sebelumnya](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) kita sudah memasang Jalantol di Windows dan membagikan folder ke HP lewat browser. Kali ini kita naik satu level, ke skenario yang paling sering saya alami sendiri:

> Model di-training semalaman di **DGX Spark**. Paginya saya ingin membuka checkpoint, log, dan sampel gambarnya di **PC Windows**, untuk dianalisis, dipresentasikan, atau sekadar dicadangkan.

Caranya selama ini? Flashdisk, `scp` yang harus diulang dari awal kalau putus, atau upload ke cloud lalu download lagi. Semuanya lambat dan merepotkan, apalagi kalau checkpoint-nya ratusan MB dan log-nya ribuan file kecil.

Dengan Jalantol, alurnya jadi begini: **Spark membagikan folder, Windows menjalankan satu perintah `sync`.** Ribuan file kecil diunduh paralel. Transfer yang putus bisa dilanjutkan. Checkpoint yang berubah sedikit cukup dikirim bagian yang berubah saja. Semua lewat koneksi Tailscale yang terenkripsi, tanpa membuka port ke internet.

Semua output di artikel ini **asli**, hasil menjalankan build rilis 0.8.0. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

---

## Daftar isi

1. [Gambaran besarnya](#1-gambaran-besarnya)
2. [Yang perlu disiapkan](#2-yang-perlu-disiapkan)
3. [Langkah 1: Pastikan Spark dan PC saling terhubung lewat Tailscale](#3-langkah-1-pastikan-spark-dan-pc-saling-terhubung-lewat-tailscale)
4. [Langkah 2: Pasang Jalantol di DGX Spark](#4-langkah-2-pasang-jalantol-di-dgx-spark)
5. [Langkah 3: Bagikan folder hasil training dari Spark](#5-langkah-3-bagikan-folder-hasil-training-dari-spark)
6. [Langkah 4: Masukkan access key di Windows dengan aman](#6-langkah-4-masukkan-access-key-di-windows-dengan-aman)
7. [Langkah 5: Intip isi share dari Windows](#7-langkah-5-intip-isi-share-dari-windows)
8. [Langkah 6: Lihat rencananya dulu dengan `--dry-run`](#8-langkah-6-lihat-rencananya-dulu-dengan---dry-run)
9. [Langkah 7: Sync sungguhan](#9-langkah-7-sync-sungguhan)
10. [Saat training menghasilkan checkpoint baru](#10-saat-training-menghasilkan-checkpoint-baru)
11. [Kalau koneksi putus di tengah jalan](#11-kalau-koneksi-putus-di-tengah-jalan)
12. [Sync otomatis setiap jam](#12-sync-otomatis-setiap-jam)
13. [Arah sebaliknya: kirim dataset dari Windows ke Spark](#13-arah-sebaliknya-kirim-dataset-dari-windows-ke-spark)
14. [Bonus: sync dua arah](#14-bonus-sync-dua-arah)
15. [Troubleshooting](#15-troubleshooting)
16. [Contekan perintah](#16-contekan-perintah)

---

## 1. Gambaran besarnya

Ada dua peran di sini:

- **Host** adalah mesin yang **membagikan** folder dengan `jalantol serve`. Di artikel ini host-nya DGX Spark.
- **Client** adalah mesin yang **mengambil** isi folder itu dengan `jalantol sync`. Di artikel ini client-nya PC Windows.

```mermaid
flowchart LR
    A["DGX Spark<br/>jalantol serve ~/hasil-training --tailscale"] -- "Tailscale (terenkripsi)" --> B["PC Windows<br/>jalantol sync 100.64.0.10 D:\Dari-Spark"]
```

Beberapa sifat `sync` yang perlu kamu pegang sejak awal:

- **Yang disalin adalah seluruh folder yang dibagikan**, termasuk subfolder. Mau menyalin sebagian saja? Bagikan subfolder itu sebagai share sendiri.
- **Default-nya aman.** Sync hanya **menambah** file yang belum ada. File yang berbeda di PC tidak ditimpa (kecuali kamu minta dengan `--replace`), dan file tambahan di PC tidak dihapus.
- **Penghapusan tidak pernah ikut disalin.** Menghapus file di Spark tidak akan menghapus salinannya di PC.
- **Setiap file diperiksa dengan SHA-256** sebelum dipasang di tempatnya. File yang rusak di jalan tidak akan pernah muncul sebagai file "jadi".

---

## 2. Yang perlu disiapkan

- **PC Windows dengan Jalantol 0.8.0.** Kalau belum, ikuti [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) sampai langkah cek versi. Contoh di artikel ini dijalankan dari folder `C:\Users\nama\AppData\Local\Programs\Jalantol`. Kalau kamu sudah menambahkan Jalantol ke PATH, cukup ketik `jalantol` tanpa `.\` dan `.exe`.
- **DGX Spark** (atau mesin Ubuntu ARM64 lain) yang bisa kamu akses lewat terminal, langsung atau lewat SSH.
- **Tailscale di kedua mesin**, login dengan akun yang sama (satu *tailnet*). Cara memasangnya di Windows ada di [panduan sebelumnya, bagian 11.2](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#112-pasang-tailscale). Di Spark, ikuti petunjuk Linux di situs resmi Tailscale.
- **Ruang disk di PC** yang cukup untuk seluruh folder yang akan kamu salin, plus sedikit cadangan untuk file sementara.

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

> 💡 **Pakai nama, bukan angka?** Bisa. Kalau Tailscale CLI terpasang di PC (biasanya ikut terpasang bersama aplikasi Tailscale Windows), `.\jalantol.exe devices` menampilkan daftar perangkat di tailnet-mu. Kamu bisa memakai nama perangkat itu, misalnya `spark-dgx`, sebagai pengganti `100.64.0.10`. Supaya mudah diikuti, artikel ini tetap memakai alamat IP.

---

## 4. Langkah 2: Pasang Jalantol di DGX Spark

Spark memakai prosesor ARM64 dan Ubuntu, jadi butuh build Linux ARM64, bukan ZIP Windows. Ada dua cara.

### 4.1 Cara A: Unduh build siap pakai (paling cepat)

**Mulai Jalantol 0.8.1**, setiap rilis menyertakan arsip Linux ARM64. Di Spark:

```bash
cd ~/Downloads
# Unduh Jalantol-0.8.1-linux-arm64.tar.gz dan file .sha256-nya dari halaman Releases:
# https://github.com/gungunfebrianza/jalantol/releases/latest
sha256sum -c Jalantol-0.8.1-linux-arm64.tar.gz.sha256
tar -xzf Jalantol-0.8.1-linux-arm64.tar.gz
sudo install Jalantol-0.8.1-linux-arm64/jalantol /usr/local/bin/jalantol
jalantol --version
```

`sha256sum -c` harus menjawab `OK`. Arsip `.tar.gz` menyimpan izin eksekusi, jadi tidak perlu `chmod`. Di dalamnya juga ada `START-HERE.txt` dan panduan Drive.

**Untuk 0.8.0 dan sebelumnya**, rilis hanya berisi ZIP Windows. Ambil build ARM64 dari GitHub Actions; setiap perubahan di branch `main` dibangun otomatis untuk Ubuntu ARM64.

1. Buka [halaman workflow Test Jalantol](https://github.com/gungunfebrianza/jalantol/actions/workflows/test.yml) di browser dan login ke GitHub.
2. Pilih satu run yang berhasil (tanda centang hijau) di branch `main`.
3. Di bagian **Artifacts**, unduh **`jalantol-ubuntu-24.04-arm`**.
4. Pindahkan ZIP-nya ke Spark (atau unduh langsung dari browser di Spark), lalu:

```bash
mkdir -p ~/jalantol && cd ~/jalantol
unzip ~/Downloads/jalantol-ubuntu-24.04-arm.zip
chmod +x ./jalantol
sudo install ./jalantol /usr/local/bin/jalantol
jalantol --version
```

`chmod +x` diperlukan karena ZIP dari GitHub Actions tidak menyimpan izin eksekusi. Perintah `install` menaruh program di `/usr/local/bin` supaya bisa dipanggil dari folder mana saja. Build ini *headless*: tidak ada menu tray, dan memang tidak perlu untuk Spark.

### 4.2 Cara B: Bangun dari source

Kalau kamu lebih suka membangun sendiri, pasang Rust stable lewat [rustup](https://rustup.rs), lalu alat build C, `make`, dan Perl:

```bash
sudo apt install build-essential perl
cargo install --git https://github.com/gungunfebrianza/jalantol --tag v0.8.0 --locked
jalantol --version
```

Kalau Spark ini hanya akan dipakai untuk **berbagi dan sync** (tanpa backup Google Drive), tambahkan `--no-default-features`. Build-nya lebih kecil dan lebih cepat dikompilasi, karena SQLCipher dan OpenSSL untuk fitur Drive tidak ikut dibangun.

Apa pun caranya, pastikan `jalantol --version` menampilkan versi yang sama dengan di PC, yaitu `jalantol 0.8.0`.

---

## 5. Langkah 3: Bagikan folder hasil training dari Spark

Misalkan hasil training ada di `~/hasil-training`:

```text
hasil-training/
├── README.txt
├── config.yaml
├── checkpoints/   (model-step-8000.safetensors, model-step-12000.safetensors)
├── logs/          (2.000-an file JSON kecil, satu per langkah logging)
└── samples/       (sampel gambar PNG)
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

---

## 6. Langkah 4: Masukkan access key di Windows dengan aman

Setiap perintah `jalantol` di PC butuh access key dari Spark. Ada dua cara memberikannya.

**Cara 1, paling sederhana:** jalankan saja perintahnya. Mulai 0.8.1, Jalantol bertanya `Access key (input hidden):` dan key yang kamu tempel **tidak terlihat** di layar: tempel, lalu tekan Enter. (Versi 0.8.0 masih bertanya `Access key (visible input):` dan menampilkan key-nya.)

Kekurangannya, key ditanyakan lagi di setiap perintah.

**Cara 2, untuk banyak perintah berturut-turut:** simpan key di variabel lingkungan `JALANTOL_TOKEN` untuk jendela PowerShell ini saja, tanpa terlihat di layar dan tanpa tersimpan di riwayat perintah:

```powershell
$k = Read-Host "Access key" -AsSecureString
$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', $k).Password
Remove-Variable k
```

Tempel key saat diminta (yang muncul hanya bintang-bintang), lalu tekan Enter. Semua perintah `jalantol` di jendela ini akan memakai key tersebut. Setelah selesai, hapus lagi:

```powershell
Remove-Item Env:JALANTOL_TOKEN
```

> ⚠️ Jangan menulis key langsung seperti `$env:JALANTOL_TOKEN = "e3b0..."`. Perintah semacam itu tersimpan di riwayat PowerShell (PSReadLine) dan bisa dibaca orang lain yang memakai akun Windows-mu.

Key yang valid terdiri dari 32 sampai 128 huruf atau angka ASCII. Kalau kamu salah tempel, misalnya kosong atau terpotong, Jalantol menolaknya dengan pesan `Error: use an access key of 32–128 ASCII letters and digits`.

---

## 7. Langkah 5: Intip isi share dari Windows

Sebelum menyalin apa pun, lihat dulu isinya:

```powershell
.\jalantol.exe ls 100.64.0.10
.\jalantol.exe ls 100.64.0.10 checkpoints
```

![Output jalantol ls: folder checkpoints, logs, samples, file README.txt dan config.yaml, lalu isi folder checkpoints dengan dua file safetensors](images/2026-12-24-sync-dgx-spark-ke-windows/01-ls-isi-share.png)

*Folder ditandai `<DIR>`. Angka di depan file adalah ukurannya dalam byte. Checkpoint terbesar di contoh ini 400 MB.*

Lebih suka melihat dengan mata? Buka `http://100.64.0.10:7433/` (alamat dari baris `Open:`) di browser PC, lalu tempel key-nya. Tampilannya sama seperti di [panduan sebelumnya, bagian 10.3](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#103-buka-di-browser). Kamu bisa mencari file, mengunduh satu per satu, atau mencentang beberapa lalu mengunduhnya sebagai ZIP. Untuk folder besar dengan ribuan file, `sync` jauh lebih cocok. Kita lanjut ke sana.

---

## 8. Langkah 6: Lihat rencananya dulu dengan `--dry-run`

Biasakan selalu melihat rencana sebelum menyalin. `--dry-run` hanya mencetak apa yang **akan** dilakukan, tanpa menulis satu file pun:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --dry-run | Select-Object -Last 6
```

`Select-Object -Last 6` hanya untuk memotong tampilan supaya pendek. Tanpa itu, kamu akan melihat satu baris per file.

![Output sync --dry-run: beberapa baris ADD samples/sample-xx.png dan ringkasan 2029 planned, 0 identical, 0 changed files skipped](images/2026-12-24-sync-dgx-spark-ke-windows/02-sync-dry-run.png)

*Setiap baris `ADD` adalah file yang belum ada di PC dan akan disalin. Baris terakhir merangkum: 2.029 file direncanakan.*

> 🆕 Mulai 0.8.5, ringkasannya berbunyi `Plan: 2029 to copy, 0 identical, 0 skipped` untuk `--dry-run` dan `Sync: 2029 copied, 0 identical, 0 skipped` untuk sync sungguhan. Ukuran di baris `ADD` dan `UPDATE` ditulis seperti baris `Transferred` (`4.2 MB`, bukan `4200000 bytes`). Artinya sama.

Folder tujuan `D:\Dari-Spark` boleh belum ada. Jalantol akan membuatnya saat sync sungguhan.

---

## 9. Langkah 7: Sync sungguhan

Hapus `--dry-run`, dan biarkan Jalantol bekerja:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark
```

![Sync pertama menyalin 2029 file, lalu sync kedua: 0 copied, 2029 identical](images/2026-12-24-sync-dgx-spark-ke-windows/03-sync-pertama.png)

*Sync pertama menyalin semuanya: 2.029 file, 0 identik. Sync kedua langsung selesai: 0 disalin, 2.029 identik.*

Beberapa hal yang terjadi di balik layar:

- **Ribuan file kecil diunduh paralel.** Jalantol 0.8.0 mengunduh sampai **32 file kecil** (di bawah 256 KiB) sekaligus, dan sampai 4 file besar sekaligus. Di pengujian pengembang di DGX Spark, 3.000 file kecil turun dari 9,1 detik menjadi 1,5 detik dibanding versi sebelumnya.
- **Setiap file diverifikasi SHA-256** dan ditulis dulu ke file sementara di sebelah tujuan. Baru setelah cocok, file dipasang dengan nama aslinya.
- **Satu file gagal tidak menghentikan yang lain.** File yang gagal dilaporkan, perintah keluar dengan error, dan file itu dicoba lagi pada sync berikutnya.

Sync kedua cepat karena Jalantol mengingat hash file di kedua sisi, berdasarkan ukuran, waktu ubah, dan identitas file. File yang tidak berubah tidak dibaca ulang. Jalantol juga membandingkan hash per folder, jadi subfolder yang identik dilewati utuh tanpa diperiksa satu per satu.

**Baris ringkasan dari 0.8.1.** Sync yang besar menampilkan kemajuan setiap beberapa detik, misalnya `... 1447 of 2030 files done, 59.6 kB transferred`, dan setiap sync ditutup dengan `Transferred 548.9 MB in 15.4 s (35.6 MB/s)`. Kalau unduhan yang terputus dilanjutkan, muncul `RESUME  path  (157286400 of 419430400 bytes kept)`: bagian yang sudah turun tidak diunduh ulang.

**Tentang baris `Hidden or unsupported entries skipped: 1 local, 0 remote` di 0.8.0:** Jalantol menyimpan catatan kerjanya sendiri di folder tujuan, seperti `.jalantol-hashes.json`, dan tidak pernah menyalinnya. Di 0.8.0 catatan itu ikut terhitung di angka "local". Itu normal, dan mulai 0.8.1 tidak dihitung lagi: baris ini hanya muncul kalau memang ada file milikmu yang dilewati.

---

## 10. Saat training menghasilkan checkpoint baru

Training jalan terus. Di Spark, checkpoint `model-step-12000.safetensors` ditimpa versi baru, dan ada file log tambahan. Jalankan sync seperti biasa:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark
```

Log baru akan disalin (`ADD`), tetapi checkpoint yang berubah **dilewati**: `SKIP changed`. Jalantol juga mengingatkan `Use --replace to update changed files from the source.` Inilah sifat default yang aman tadi: file di PC yang berbeda tidak pernah ditimpa diam-diam.

Kalau kamu memang ingin PC selalu mengikuti versi terbaru dari Spark, tambahkan `--replace`:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace
```

![Sync biasa melewati checkpoint yang berubah (SKIP changed). Dengan --replace, checkpoint di-UPDATE dan baris DELTA menunjukkan 416937098 dari 419430400 byte dipakai ulang](images/2026-12-24-sync-dgx-spark-ke-windows/04-sync-replace-delta.png)

*Perhatikan baris `DELTA`: dari 419.430.400 byte, 416.937.098 byte dipakai ulang dari salinan lama di PC. Yang benar-benar dikirim lewat jaringan hanya sekitar 2,5 MB.*

Ini fitur favorit saya untuk checkpoint. Untuk file **8 MiB ke atas** yang berubah, Jalantol memotong file menjadi potongan berdasarkan isinya (*content-defined chunks*), lalu hanya mengirim potongan yang berbeda. Hasil akhirnya tetap diverifikasi SHA-256 utuh.

> ⚠️ `--replace` menimpa file di PC yang berbeda dari Spark, **bahkan kalau file di PC lebih baru**. Kalau kamu mengedit file hasil sync di PC, misalnya `config.yaml`, salin dulu ke folder lain sebelum memakai `--replace`. Mau melihat apa saja yang akan ditimpa? Gabungkan dengan `--dry-run`, lalu cari baris `UPDATE`:
> ```powershell
> .\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --dry-run
> ```

---

## 11. Kalau koneksi putus di tengah jalan

Wi-Fi putus, laptop tertidur, atau kamu tidak sengaja menekan Ctrl+C saat checkpoint 400 MB baru setengah jalan? **Jalankan saja perintah yang sama lagi.**

File **4 MiB ke atas** yang terputus disimpan sebagai file sementara `.jalantol-*.part` di folder tujuan. Sync berikutnya melanjutkan dari bagian yang sudah ada, bukan dari nol. File yang sudah selesai tidak disentuh lagi, karena hash-nya sudah cocok.

File `.part` disimpan sampai **seminggu**, jadi transfer yang tertunda semalaman atau selama akhir pekan masih bisa dilanjutkan. Jangan menghapusnya manual saat sync masih akan dilanjutkan.

---

## 12. Sync otomatis setiap jam

Daripada mengetik perintah tiap kali training menyimpan checkpoint, minta Jalantol mengulang sendiri:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --every 3600
```

`--every 3600` artinya: selesai satu putaran, tunggu 3.600 detik (1 jam), lalu sync lagi, terus sampai kamu menekan **Ctrl+C**. Biarkan jendela PowerShell itu terbuka, boleh diminimalkan.

Mulai 0.8.1, setiap putaran diberi jam supaya mudah dibaca saat kamu kembali ke jendela itu:

```text
[2026-12-24 19:05:37] Sync started
0 copied, 2030 identical, 0 changed files skipped
Next sync at 20:05:37
```

Di 0.8.5, baris tengahnya `Sync: 0 copied, 2030 identical, 0 skipped`.

Kalau satu putaran gagal, misalnya Spark sedang reboot, Jalantol tidak menyerah. Mulai 0.8.5 ia mencoba lagi 30 detik kemudian, lalu jedanya berlipat dua setiap kali gagal lagi, paling lama 15 menit, atau sepanjang jeda normal kalau itu lebih lama (untuk `--every 3600`, paling lama satu jam). Di 0.8.1 dan 0.8.2, jedanya dimulai dari dua kali jeda normal. Pengecualiannya: kalau Spark menolak key (share-nya dimulai ulang dengan key baru), mencoba lagi tidak ada gunanya, jadi Jalantol 0.8.1 berhenti dan memintamu memasukkan key yang baru.

Satu folder hanya boleh dipakai satu sync pada satu waktu. Kalau kamu tidak sengaja menjalankan sync kedua ke folder yang sama, yang kedua langsung berhenti dengan pesan:

```text
Error: another Jalantol sync is already running for D:\Dari-Spark
```

Ini sengaja, supaya dua proses tidak saling menimpa file.

> 🆕 Ingin share di Spark tetap hidup setelah reboot, dengan key yang tidak berubah, dan sync di PC yang jalan sendiri lewat Task Scheduler? Lihat [Share DGX Spark yang Selalu Hidup](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).

---

## 13. Arah sebaliknya: kirim dataset dari Windows ke Spark

Sekarang kebalikannya: kamu menyiapkan dataset (foto berlabel) di PC dan ingin mengirimnya ke Spark untuk training. Ada dua hal yang berubah.

**Pertama, share di Spark harus bisa ditulis.** Buat folder khusus untuk menerima kiriman, dan bagikan dengan `--write`. Pakai port lain supaya tidak bentrok dengan share hasil training yang masih berjalan:

```bash
mkdir -p ~/datasets
jalantol serve ~/datasets --tailscale --write --port 7434
```

Share ini punya **access key sendiri**, berbeda dari share di port 7433. Masukkan key baru itu di PC dengan cara di [Langkah 4](#6-langkah-4-masukkan-access-key-di-windows-dengan-aman).

**Kedua, di PC tambahkan `--push`** untuk membalik arah, dan sebutkan port-nya setelah alamat:

```powershell
.\jalantol.exe sync 100.64.0.10:7434 D:\Dataset --push --dry-run
.\jalantol.exe sync 100.64.0.10:7434 D:\Dataset --push
```

![Sync --push mengirim 41 file (foto-001 sampai foto-040.jpg dan labels.csv) ke share Spark di port 7434](images/2026-12-24-sync-dgx-spark-ke-windows/05-sync-push.png)

*Isi `D:\Dataset`, 40 foto dan `labels.csv`, terkirim ke `~/datasets` di Spark.*

> 🔐 **Izin tulis berlaku untuk seluruh folder yang dibagikan.** Siapa pun yang memegang key share `--write` bisa menambah file dan, lewat sync, menimpa file di folder itu. Karena itu bagikan folder penerima khusus seperti `~/datasets`, **jangan** home folder atau folder hasil training. Hentikan share tulis begitu kirimannya selesai.

---

## 14. Bonus: sync dua arah

Kalau kamu dan Spark sama-sama mengedit isi satu folder, misalnya skrip eksperimen, ada `--two-way`. Bagikan folder itu sebagai share tulis tersendiri di Spark:

```bash
jalantol serve ~/eksperimen --tailscale --write --port 7435
```

Lalu di PC, dengan key share tersebut:

```powershell
.\jalantol.exe sync 100.64.0.10:7435 D:\Eksperimen --two-way --dry-run
.\jalantol.exe sync 100.64.0.10:7435 D:\Eksperimen --two-way --every 300
```

Mode ini mengingat versi terakhir yang disepakati kedua sisi. Edit di satu sisi menggantikan salinan yang tidak berubah di sisi lain. Kalau kedua sisi mengedit file yang sama secara berbeda, Jalantol melaporkan **konflik** dan membiarkan kedua versi apa adanya. Mode ini butuh share `--write` dan sebaiknya selalu dijalankan dari client yang sama. Buat cadangan dulu sebelum pertama kali mencobanya, dan baca detail aturannya di [README, bagian When both machines edit a file](https://github.com/gungunfebrianza/jalantol#when-both-machines-edit-a-file). Contoh lengkapnya, termasuk konflik dan file yang dihapus, ada di [Sync Dua Arah Mac dan Windows](2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md).

Untuk memindahkan hasil training, `sync` biasa satu arah (dengan atau tanpa `--replace`) sudah paling tepat dan paling sederhana.

---

## 15. Troubleshooting

![Dua pesan error: 401 Unauthorized: Invalid access key, dan read-only share. Restart with --write to upload](images/2026-12-24-sync-dgx-spark-ke-windows/06-error-kunci-dan-read-only.png)

*Dua error yang paling sering muncul: key salah, dan mencoba `--push` ke share yang hanya bisa dibaca.*

| Pesan | Artinya | Solusi |
| --- | --- | --- |
| `Error: 401 Unauthorized: Invalid access key` | Key tidak cocok dengan share yang sedang berjalan. | Ambil key terbaru dari terminal Spark (`tmux attach -t jalantol`). Setiap kali share dimulai ulang, key-nya baru. Pastikan juga kamu memakai key untuk **port yang benar** (7433 dan 7434 punya key berbeda). Mulai 0.8.1, `--every` berhenti dengan pesan ini alih-alih mencoba terus. Supaya key tetap sama setelah Spark restart, jalankan share sebagai service dengan key tetap (`jalantol service install`, 0.8.5), lalu simpan key-nya di PC dengan `jalantol key save`. Langkah lengkapnya di [Share DGX Spark yang Selalu Hidup](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md). |
| `Error: read-only share. Restart with --write to upload` | Kamu memakai `--push` atau `--two-way` ke share tanpa `--write`. | Jalankan share penerima dengan `--write`, seperti di [bagian 13](#13-arah-sebaliknya-kirim-dataset-dari-windows-ke-spark). |
| `Error: nothing is listening at 100.64.0.10:7433` (0.8.1), atau `could not reach Jalantol` diikuti `actively refused it` (0.8.0) | Alamatnya terjangkau, tetapi tidak ada share di port itu. | Cek bahwa `jalantol serve` masih berjalan di Spark dan port-nya benar. Kalau baris `Open:` di Spark menampilkan `127.0.0.1`, kamu lupa `--tailscale`. |
| `Error: could not reach 100.64.0.10:7433. Check that the host is awake…` (0.8.1), atau `could not reach Jalantol` tanpa `refused` (0.8.0), atau lama sekali | PC tidak bisa menjangkau Spark sama sekali. | Jalankan `tailscale ping 100.64.0.10`. Cek bahwa Spark menyala dan Tailscale tersambung di kedua mesin, dan bahwa `ufw` di Spark mengizinkan port 7433 di `tailscale0`. |
| `Error: use an access key of 32–128 ASCII letters and digits` | Key kosong atau terpotong saat ditempel. | Salin ulang key dengan lengkap, tanpa spasi di awal atau akhir. |
| `Error: another Jalantol sync is already running for ...` | Masih ada sync lain (misalnya yang `--every`) yang memakai folder yang sama. | Tunggu sync itu selesai, atau hentikan dengan Ctrl+C di jendelanya. |
| `SKIP changed ...` | File di PC berbeda dari Spark, dan default-nya tidak ditimpa. | Tambahkan `--replace` kalau memang ingin mengikuti versi Spark. |

Kalau ada file di Spark yang tidak ikut tersalin, ingat bahwa Jalantol sengaja melewati nama yang diawali titik (misalnya `.cache` atau `.git`), symlink, dan file khusus. Folder kosong juga tidak dibuat ulang di PC.

---

## 16. Contekan perintah

**Di DGX Spark:**

```bash
tailscale ip -4                                            # alamat Tailscale Spark
tmux new -s jalantol                                       # sesi yang tetap hidup setelah SSH ditutup
jalantol serve ~/hasil-training --tailscale                # share baca saja (port 7433)
jalantol serve ~/datasets --tailscale --write --port 7434  # share penerima kiriman
```

**Di PowerShell Windows:**

```powershell
# Opsional: key sekali untuk semua perintah, tanpa terlihat dan tanpa tersimpan di riwayat
$k = Read-Host "Access key" -AsSecureString
$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', $k).Password; Remove-Variable k

.\jalantol.exe ls 100.64.0.10                                       # lihat isi share
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --dry-run             # rencana saja
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark                       # tambah file baru
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace             # ikuti versi terbaru
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --every 3600  # otomatis tiap jam
.\jalantol.exe sync 100.64.0.10:7434 D:\Dataset --push              # kirim dataset ke Spark

Remove-Item Env:JALANTOL_TOKEN                                      # selesai: hapus key
```

---

Sekarang hasil training semalaman bisa langsung kamu buka di PC pagi harinya, cukup dengan satu perintah. Kalau artikel ini membantu, bagikan ke teman satu lab. Kalau ada langkah yang membingungkan, kabari kami supaya bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.0. Semua screenshot berisi output asli dari perintah yang benar-benar dijalankan dengan build rilis Windows 0.8.0 yang diunduh dari GitHub. Supaya alamat Tailscale dan key sungguhan tidak tersebar, share "Spark" untuk screenshot dijalankan dengan build yang sama di PC Windows, berisi data demo (checkpoint acak 400 MB dan 120 MB, 2.000-an log JSON, dan 24 gambar), dengan access key contoh. Di screenshot, alamat `127.0.0.1` ditampilkan sebagai alamat contoh `100.64.0.10`, dan folder kerja sebagai `D:\Dari-Spark` dan `D:\Dataset`. Output di sisi Spark (Linux) mengikuti format yang dicetak program yang sama, dengan alamat dan key contoh. Angka 9,1 dan 1,5 detik berasal dari pengujian pengembang di DGX Spark sungguhan.*
