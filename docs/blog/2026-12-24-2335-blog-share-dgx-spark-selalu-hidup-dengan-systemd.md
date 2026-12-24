---
title: "Share DGX Spark yang Selalu Hidup: systemd, Key Tetap, dan Sync Otomatis dari Windows"
date: 2026-12-24 23:35
author: Tim pengembang Jalantol
version: Jalantol 0.8.2 (berlaku juga untuk 0.8.1)
tags: [tutorial, dgx-spark, linux, systemd, windows, task-scheduler, sync, tailscale]
---

# Share DGX Spark yang Selalu Hidup: systemd, Key Tetap, dan Sync Otomatis dari Windows

Halo lagi, teman-teman komunitas! 👋

Di [artikel sebelumnya](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md) kita sudah memindahkan hasil training dari DGX Spark ke PC Windows dengan `jalantol sync`. Share-nya dijalankan di dalam `tmux`, dan sync otomatis memakai `--every 3600` di jendela PowerShell.

Cara itu bagus untuk mulai, tapi setelah beberapa minggu dipakai, saya menemukan tiga hal yang mengganggu:

1. **Spark reboot (update driver, mati listrik), share ikut mati.** Saya harus SSH lagi, membuka `tmux`, dan menjalankan `serve` dari awal.
2. **Setiap kali share dimulai, access key-nya baru.** Sync otomatis di PC langsung berhenti dengan `401 Unauthorized`, dan saya harus menyalin key baru ke PC.
3. **Sync di PC hanya jalan selama jendela PowerShell terbuka.** PC restart, sync otomatis pun berhenti.

Di artikel ini kita bereskan ketiganya, sehingga hasilnya **berjalan sendiri tanpa disentuh**:

- Di Spark, share dijalankan oleh **systemd** sebagai *user service*. Ia menyala sendiri saat Spark boot, walaupun belum ada yang login, dan hidup lagi sendiri kalau berhenti karena error.
- Share memakai **access key tetap** yang disimpan di file yang hanya bisa dibaca akunmu. Reboot tidak lagi mengganti key.
- Di Windows, **Task Scheduler** menjalankan sync setiap jam. Key-nya disimpan **terenkripsi oleh Windows** untuk akunmu saja, bukan sebagai teks biasa.

Semua output Windows di artikel ini **asli**, hasil menjalankan build rilis 0.8.2. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

---

## Daftar isi

1. [Masalahnya: key baru setiap kali share dimulai](#1-masalahnya-key-baru-setiap-kali-share-dimulai)
2. [Gambaran solusinya](#2-gambaran-solusinya)
3. [Yang perlu disiapkan](#3-yang-perlu-disiapkan)
4. [Langkah 1: Buat access key tetap di Spark](#4-langkah-1-buat-access-key-tetap-di-spark)
5. [Langkah 2: Tulis service systemd](#5-langkah-2-tulis-service-systemd)
6. [Langkah 3: Nyalakan dan periksa service-nya](#6-langkah-3-nyalakan-dan-periksa-service-nya)
7. [Langkah 4: Tetap hidup walaupun kamu logout (`enable-linger`)](#7-langkah-4-tetap-hidup-walaupun-kamu-logout-enable-linger)
8. [Langkah 5: Uji dengan reboot sungguhan](#8-langkah-5-uji-dengan-reboot-sungguhan)
9. [Langkah 6: Simpan key di Windows, terenkripsi](#9-langkah-6-simpan-key-di-windows-terenkripsi)
10. [Langkah 7a: Cara cepat, `--every` di jendela PowerShell](#10-langkah-7a-cara-cepat---every-di-jendela-powershell)
11. [Langkah 7b: Cara rapi, Task Scheduler setiap jam](#11-langkah-7b-cara-rapi-task-scheduler-setiap-jam)
12. [Mengganti key](#12-mengganti-key)
13. [Menghentikan dan mencopot semuanya](#13-menghentikan-dan-mencopot-semuanya)
14. [Checklist keamanan](#14-checklist-keamanan)
15. [Troubleshooting](#15-troubleshooting)
16. [Contekan perintah](#16-contekan-perintah)

---

## 1. Masalahnya: key baru setiap kali share dimulai

Saat `jalantol serve` dijalankan tanpa pengaturan apa pun, ia membuat access key acak baru. Ini sengaja: share sekali pakai yang kamu jalankan sebentar untuk mengirim file ke teman tidak meninggalkan key lama yang masih berlaku besok.

Untuk share yang memang ingin selalu hidup, perilaku itu malah merepotkan. Lihat apa yang terjadi pada sync otomatis di PC ketika share di Spark dimulai ulang:

![Sync --every 10 di PowerShell: putaran pertama berhasil, putaran kedua berhenti dengan 401 Unauthorized: Invalid access key. A share makes a new key each time it starts: copy the current key from the host and try again](images/2026-12-24-share-dgx-spark-selalu-hidup/01-sync-berhenti-kunci-baru.png)

*Putaran pertama berhasil. Di antara putaran pertama dan kedua, share di Spark dimulai ulang dan membuat key baru. Putaran kedua ditolak, dan sync berhenti. Untuk demo ini, jeda sync dipersingkat menjadi 10 detik.*

Kenapa sync tidak mencoba lagi saja? Karena mencoba lagi dengan key yang sudah ditolak tidak akan pernah berhasil. Sejak 0.8.1, Jalantol berhenti dan memberi tahu penyebabnya, daripada mengulang tanpa akhir.

Solusinya bukan membuat sync lebih "ngotot", tapi membuat **key-nya tidak berubah**.

---

## 2. Gambaran solusinya

```text
DGX Spark (Linux)                                   PC Windows
──────────────────────────────────                  ─────────────────────────────────────
~/.config/jalantol/share.env                        %LOCALAPPDATA%\Programs\Jalantol\
  JALANTOL_TOKEN=<key tetap>     (chmod 600)          spark-key.xml   (key, dienkripsi Windows)
                                                      sync-spark.ps1  (satu putaran sync)
systemd --user                                        sync-spark.log  (catatan setiap putaran)
  jalantol-share.service
    jalantol serve ~/hasil-training --tailscale     Task Scheduler
    hidup lagi sendiri kalau berhenti                 "Jalantol sync dari Spark", setiap jam
                                                          │
           ▲                                              │
           └──────────── Tailscale (terenkripsi) ─────────┘
```

Satu prinsip yang kita pegang: **key tidak pernah ditulis sebagai teks biasa di tempat yang bisa dibaca orang lain.** Di Spark, key ada di file yang hanya bisa dibaca akunmu. Di Windows, key dienkripsi dengan DPAPI, sehingga file `spark-key.xml` tidak berguna di komputer lain atau di akun Windows lain.

---

## 3. Yang perlu disiapkan

- **DGX Spark** dengan Jalantol 0.8.1 atau lebih baru di `/usr/local/bin/jalantol`. Cara memasangnya ada di [bagian 4 artikel sync DGX](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md#4-langkah-2-pasang-jalantol-di-dgx-spark). Cek dengan `jalantol --version`.
- **PC Windows** dengan Jalantol versi yang sama di `%LOCALAPPDATA%\Programs\Jalantol`, seperti di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
- **Tailscale** aktif di kedua perangkat, dalam satu tailnet. Catat alamat Tailscale Spark dengan `tailscale ip -4`. Di artikel ini saya memakai alamat contoh `100.64.0.10`; ganti dengan alamatmu sendiri.
- **Folder yang dibagikan**, misalnya `~/hasil-training`.
- **Kalau share lama masih jalan di `tmux`**, hentikan dulu: `tmux attach -t jalantol`, lalu **Ctrl+C**. Dua share tidak bisa memakai port yang sama.

---

## 4. Langkah 1: Buat access key tetap di Spark

Jalantol membaca key dari variabel `JALANTOL_TOKEN`. Kalau variabel itu ada, `serve` memakainya, alih-alih membuat key acak. Kita simpan variabel itu di sebuah file:

```bash
mkdir -p ~/.config/jalantol
printf 'JALANTOL_TOKEN=%s\n' "$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" > ~/.config/jalantol/share.env
chmod 600 ~/.config/jalantol/share.env
```

Penjelasan baris kedua, dari dalam ke luar:

- `head -c 24 /dev/urandom` mengambil 24 byte acak dari generator acak kernel.
- `od -An -tx1 | tr -d ' \n'` mengubahnya menjadi 48 karakter heksadesimal tanpa spasi.
- `printf 'JALANTOL_TOKEN=%s\n'` menulisnya dalam format `NAMA=nilai` yang dimengerti systemd.

Hasilnya sama kuatnya dengan key acak yang dibuat `serve` sendiri: 24 byte acak, 48 karakter heksadesimal.

`chmod 600` membuat file hanya bisa dibaca dan ditulis oleh akunmu. **Jangan lewatkan langkah ini.** Tanpa itu, pengguna lain di Spark bisa membaca key-nya.

Mau memakai key buatan sendiri? Boleh, asal panjangnya **32 sampai 128 karakter** dan hanya berisi huruf dan angka ASCII. Key yang terlalu pendek ditolak sebelum share dimulai:

```text
Error: use an access key of 32–128 ASCII letters and digits
```

Saran saya: pakai yang acak. Key yang kamu karang sendiri hampir selalu lebih mudah ditebak.

---

## 5. Langkah 2: Tulis service systemd

systemd adalah pengelola layanan di Ubuntu, termasuk DGX OS. Selain layanan sistem yang butuh `sudo`, systemd juga menjalankan **user service**: layanan milik akunmu sendiri, tanpa hak root. Share Jalantol cukup memakai user service, karena ia hanya perlu membaca folder di home-mu.

Buat file service-nya:

```bash
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/jalantol-share.service <<'UNIT'
[Unit]
Description=Jalantol share
After=network-online.target tailscaled.service

[Service]
EnvironmentFile=%h/.config/jalantol/share.env
ExecStart=/usr/local/bin/jalantol serve %h/hasil-training --tailscale
# Tailscale may still be connecting at boot: try again until it is.
Restart=on-failure
RestartSec=10
# Stop like Ctrl+C, so open transfers finish first.
KillSignal=SIGINT

[Install]
WantedBy=default.target
UNIT
```

Arti setiap baris:

| Baris | Artinya |
| --- | --- |
| `Description=` | Nama yang tampil di `systemctl status`. |
| `After=` | Petunjuk urutan saat boot. Lihat catatan di bawah tabel. |
| `EnvironmentFile=` | Membaca `JALANTOL_TOKEN` dari file di Langkah 1. `%h` berarti folder home-mu. |
| `ExecStart=` | Perintah share-nya, sama persis dengan yang dulu kamu ketik di `tmux`. Ganti `hasil-training` dengan foldermu. |
| `Restart=on-failure` | Kalau `serve` berhenti karena error, systemd menjalankannya lagi. |
| `RestartSec=10` | Tunggu 10 detik sebelum mencoba lagi. |
| `KillSignal=SIGINT` | Saat service dihentikan, systemd mengirim sinyal yang sama dengan **Ctrl+C**. |
| `WantedBy=default.target` | Service ikut menyala setiap kali systemd milik akunmu menyala. |

**Kenapa `Restart=on-failure` penting saat boot?** Opsi `--tailscale` menanyakan alamat Tailscale ke perintah `tailscale ip -4`. Di detik-detik pertama setelah boot, Tailscale sering belum tersambung. `serve` lalu berhenti dengan pesan `tailscale ip -4 failed. Check that Tailscale is connected or use --bind`, dan 10 detik kemudian systemd mencoba lagi. Setelah Tailscale tersambung, share pun jalan.

Baris `After=` membantu di sistem yang mendukungnya, tapi jangan diandalkan. User service tidak bisa benar-benar menunggu service sistem seperti `tailscaled`. Yang menjamin share akhirnya jalan adalah `Restart=`.

**Kenapa `KillSignal=SIGINT`?** Tanpa baris ini, systemd menghentikan `serve` dengan `SIGTERM`, dan prosesnya langsung mati di tengah transfer. Data tidak rusak, karena file yang belum selesai di PC disimpan sebagai `.part` dan dilanjutkan di sync berikutnya. Tapi dengan `SIGINT`, `serve` berhenti seperti saat kamu menekan Ctrl+C: ia mencetak `Stopping: finishing open transfers…` dan memberi transfer yang sedang jalan waktu hingga 10 detik untuk selesai.

> 💡 **Share yang bisa ditulisi.** Untuk share penerima kiriman dari PC (artikel sebelumnya, bagian 13), buat service kedua, misalnya `jalantol-datasets.service`, dengan `ExecStart=/usr/local/bin/jalantol serve %h/datasets --tailscale --write --port 7434` dan file key-nya sendiri. Satu key per share: key share baca saja tidak boleh bisa dipakai untuk menulis.

---

## 6. Langkah 3: Nyalakan dan periksa service-nya

```bash
systemctl --user daemon-reload
systemctl --user enable --now jalantol-share
systemctl --user status jalantol-share
```

- `daemon-reload` membuat systemd membaca file service yang baru.
- `enable --now` mendaftarkan service supaya menyala otomatis (`enable`) dan langsung menjalankannya (`--now`).
- `status` menampilkan keadaannya. Yang kamu cari adalah baris **`Active: active (running)`**. Di bawahnya ada beberapa baris log terakhir.

Untuk melihat output share lengkap, termasuk banner-nya:

```bash
journalctl --user -u jalantol-share -n 20
```

Banner-nya sama dengan saat kamu menjalankan `serve` sendiri (alamat dan key di bawah hanya contoh):

```text
Jalantol  |  read only
Folder: /home/nama/hasil-training
Open: http://100.64.0.10:7433/
Access key: 3f9a1c0e7b2d4a6f8e1b5c9d0a7e3f2b6c4d8e0a1b9f7c5d
Press Ctrl+C to stop.
```

Kalau statusnya `activating (auto-restart)`, berarti `serve` berhenti dan sedang menunggu untuk dicoba lagi. Lihat pesan error-nya dengan `journalctl` di atas, lalu cocokkan dengan [tabel troubleshooting](#15-troubleshooting).

> ⚠️ **Key ikut tercatat di journal.** Karena banner dicetak ke output, baris `Access key:` tersimpan di journal systemd. Kamu sendiri bisa melihatnya dengan `journalctl`, dan itu praktis. Tapi `root` dan anggota grup `adm` atau `systemd-journal` juga bisa membaca journal. Di Spark pribadi yang hanya kamu pakai, ini wajar. Di Spark bersama satu lab, periksa siapa saja anggota grup itu dengan `getent group adm systemd-journal`.

Untuk menyalin key ke PC nanti, ambil langsung dari file-nya:

```bash
cut -d= -f2 ~/.config/jalantol/share.env
```

---

## 7. Langkah 4: Tetap hidup walaupun kamu logout (`enable-linger`)

Ada satu jebakan pada user service. Secara bawaan, systemd milik akunmu hanya hidup **selama kamu login**. Begitu sesi SSH terakhir ditutup, semua user service ikut berhenti. Setelah reboot, service baru menyala saat kamu login.

Itu bukan yang kita mau. Matikan perilaku itu dengan *linger*:

```bash
loginctl enable-linger "$USER"
loginctl show-user "$USER" -p Linger
```

Baris kedua harus menjawab `Linger=yes`. Sekarang systemd milik akunmu menyala saat Spark boot, sebelum ada yang login, dan tetap hidup setelah kamu logout.

> ℹ️ `enable-linger` untuk akun sendiri biasanya tidak butuh `sudo`. Kalau ditolak, jalankan `sudo loginctl enable-linger "$USER"`.

---

## 8. Langkah 5: Uji dengan reboot sungguhan

Konfigurasi yang belum pernah diuji dengan reboot belum bisa dipercaya. Selagi semuanya masih segar di kepala, uji sekarang:

```bash
sudo reboot
```

Tunggu satu sampai dua menit, **jangan login ke Spark**, lalu dari PowerShell di PC:

```powershell
.\jalantol.exe ls 100.64.0.10
```

Masukkan key dari Langkah 1 saat diminta. Kalau isi folder `hasil-training` muncul, berarti:

- service menyala sendiri saat boot (`enable`),
- tanpa ada yang login (`enable-linger`),
- setelah menunggu Tailscale tersambung (`Restart=`),
- dengan key yang sama seperti sebelum reboot (`share.env`).

Kalau yang muncul `nothing is listening at 100.64.0.10:7433`, tunggu sebentar lagi lalu ulangi. Kalau tetap gagal, SSH ke Spark dan lihat `systemctl --user status jalantol-share`.

---

## 9. Langkah 6: Simpan key di Windows, terenkripsi

Sync otomatis di PC juga butuh key. Kita tidak mau mengetiknya setiap kali, tapi juga tidak mau menyimpannya sebagai teks biasa. Windows punya fitur untuk ini: **DPAPI**, enkripsi yang terikat ke akun Windows-mu di PC ini.

Buka PowerShell **sebagai akunmu sendiri** (bukan "Run as administrator"), lalu:

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
Read-Host "Access key Spark" -AsSecureString | Export-Clixml .\spark-key.xml
```

Tempel key dari Spark, lalu tekan **Enter**. Yang kamu ketik tidak terlihat di layar, dan tidak tersimpan di riwayat PowerShell.

File `spark-key.xml` berisi key yang sudah dienkripsi. Hanya akun Windows yang sama, di PC yang sama, yang bisa membukanya. Disalin ke flashdisk atau dibuka dari akun lain, isinya tidak bisa didekripsi.

Untuk memakai key itu sesekali dari PowerShell, misalnya untuk `ls`:

```powershell
$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', (Import-Clixml .\spark-key.xml)).Password
.\jalantol.exe ls 100.64.0.10
Remove-Item Env:JALANTOL_TOKEN
```

Baris terakhir menghapus key dari jendela PowerShell itu setelah selesai dipakai.

---

## 10. Langkah 7a: Cara cepat, `--every` di jendela PowerShell

Cara paling sederhana masih sama seperti artikel sebelumnya: biarkan satu jendela PowerShell menjalankan sync setiap jam.

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', (Import-Clixml .\spark-key.xml)).Password
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --every 3600
```

Bedanya, sekarang key-nya tetap. Spark boleh reboot di tengah jalan, dan sync di PC akan menunggu lalu melanjutkan sendiri:

![Sync --every 10: putaran pertama berhasil, putaran kedua gagal karena nothing is listening, Next attempt in 20 s, lalu putaran ketiga berhasil lagi dengan key yang sama](images/2026-12-24-share-dgx-spark-selalu-hidup/02-sync-bertahan-restart.png)

*Di antara putaran pertama dan kedua, share di "Spark" dihentikan. Putaran kedua gagal dengan `nothing is listening`, dan Jalantol menunggu lebih lama sebelum mencoba lagi. Begitu share hidup kembali dengan key yang sama, putaran ketiga berhasil seperti biasa. Untuk demo ini, jedanya dipersingkat menjadi 10 detik.*

Setelah putaran yang gagal, jedanya menjadi dua kali jeda normal, lalu berlipat dua lagi setiap kali gagal berikutnya. Jeda itu dibatasi 15 menit, atau sepanjang jeda normal kalau jeda normalnya lebih panjang. Jadi dengan `--every 3600`, sync yang gagal dicoba lagi satu jam kemudian.

Kekurangan cara ini: begitu PC restart atau jendelanya tertutup, sync berhenti. Untuk sync yang benar-benar otomatis, pakai cara berikutnya.

---

## 11. Langkah 7b: Cara rapi, Task Scheduler setiap jam

**Task Scheduler** adalah penjadwal bawaan Windows. Kita minta ia menjalankan satu putaran sync setiap jam. Sync yang terlewat karena PC tidur atau mati dijalankan begitu PC menyala lagi.

### 11.1 Script satu putaran sync

Buat file `sync-spark.ps1` di folder Jalantol. Cara paling mudah: tempel seluruh blok ini ke PowerShell. Ganti dulu `100.64.0.10` dan `D:\Dari-Spark` di dalamnya kalau berbeda.

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
@'
# sync-spark.ps1: satu putaran sync dari Spark ke PC ini.
# Key dibaca dari file yang dienkripsi Windows (DPAPI) untuk akun ini saja.
$Spark  = "100.64.0.10"
$Tujuan = "D:\Dari-Spark"
$Folder = "$env:LOCALAPPDATA\Programs\Jalantol"
$Log    = "$Folder\sync-spark.log"

# Log tidak dibiarkan membengkak: sisakan 2.000 baris terakhir.
if ((Test-Path $Log) -and (Get-Item $Log).Length -gt 1MB) {
    (Get-Content $Log -Tail 2000) | Set-Content $Log -Encoding utf8
}

$key = Import-Clixml "$Folder\spark-key.xml"
$env:JALANTOL_TOKEN = [Net.NetworkCredential]::new('', $key).Password
"[$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')] Sync dimulai" | Add-Content $Log -Encoding utf8
& "$Folder\jalantol.exe" sync $Spark $Tujuan --replace 2>&1 |
    ForEach-Object { "$_" } | Add-Content $Log -Encoding utf8
$hasil = $LASTEXITCODE
Remove-Item Env:JALANTOL_TOKEN
"[$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')] Selesai, kode $hasil" | Add-Content $Log -Encoding utf8
exit $hasil
'@ | Set-Content .\sync-spark.ps1 -Encoding utf8
```

Yang dilakukan script ini:

1. Memangkas log kalau sudah lebih dari 1 MB.
2. Membuka key dari `spark-key.xml`, hanya di dalam proses ini.
3. Menjalankan **satu** putaran `sync --replace` (tanpa `--every`, karena pengulangannya diurus Task Scheduler) dan mencatat semua outputnya ke `sync-spark.log`, diapit jam mulai dan jam selesai.
4. Menghapus key dari environment dan keluar dengan kode hasil sync: `0` berarti berhasil, selain itu berarti gagal.

`--replace` membuat file yang berubah di Spark, misalnya checkpoint yang ditimpa, ikut diperbarui di PC. File yang kamu hapus di Spark **tidak** dihapus di PC. Jalantol tidak pernah menyebarkan penghapusan.

### 11.2 Coba jalankan sendiri dulu

Sebelum dijadwalkan, pastikan script-nya jalan. Perintah di bawah menjalankannya persis seperti nanti dijalankan Task Scheduler:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\sync-spark.ps1; "Kode keluar: $LASTEXITCODE"
Get-Content .\sync-spark.log -Tail 8
```

![Menjalankan sync-spark.ps1: Kode keluar 0, lalu log berisi Sync dimulai, UPDATE dan DELTA checkpoints/model-step-12000.safetensors dengan 416705725 of 419430400 bytes reused, Transferred 2.7 MB, dan Selesai, kode 0](images/2026-12-24-share-dgx-spark-selalu-hidup/03-script-sync-manual.png)

*Di antara dua sync, training di "Spark" menimpa checkpoint 400 MB. Jalantol hanya mengirim bagian yang berubah (`DELTA ... bytes reused`), 2,7 MB saja. Kode keluar `0` artinya berhasil.*

`-ExecutionPolicy Bypass` dibutuhkan karena Windows secara bawaan menolak menjalankan file `.ps1` buatan sendiri. Opsi ini berlaku hanya untuk perintah itu, tidak mengubah pengaturan Windows.

Sekarang coba juga saat Spark tidak bisa dihubungi, supaya kamu tahu seperti apa kegagalan di log:

![Menjalankan sync-spark.ps1 saat share mati: Kode keluar 1, dan log berisi Error: nothing is listening at 100.64.0.10:7433 lalu Selesai, kode 1](images/2026-12-24-share-dgx-spark-selalu-hidup/04-script-sync-gagal.png)

*Share di "Spark" sedang mati. Script keluar dengan kode `1`, dan penyebabnya tercatat di log. Task Scheduler akan mencobanya lagi satu jam kemudian.*

### 11.3 Daftarkan ke Task Scheduler

Masih di PowerShell yang sama (bukan sebagai administrator):

```powershell
$dir = "$env:LOCALAPPDATA\Programs\Jalantol"
$action = New-ScheduledTaskAction -Execute "powershell.exe" `
    -Argument "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$dir\sync-spark.ps1`""
$trigger = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1) `
    -RepetitionInterval (New-TimeSpan -Hours 1)
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -MultipleInstances IgnoreNew `
    -ExecutionTimeLimit (New-TimeSpan -Hours 12) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName "Jalantol sync dari Spark" -Action $action -Trigger $trigger `
    -Settings $settings -Description "Sync hasil training dari DGX Spark setiap jam"
```

Arti setiap bagian:

| Bagian | Artinya |
| --- | --- |
| `-WindowStyle Hidden` | Jendela PowerShell disembunyikan. Kadang masih berkedip sekejap saat task mulai. |
| `-Once -At ... -RepetitionInterval 1 jam` | Mulai satu menit lagi, lalu ulangi setiap jam, tanpa batas. |
| `-StartWhenAvailable` | Kalau jadwal terlewat karena PC tidur atau mati, jalankan begitu PC menyala. |
| `-MultipleInstances IgnoreNew` | Kalau sync sebelumnya belum selesai, misalnya sedang menyalin checkpoint besar, jangan mulai yang baru. |
| `-ExecutionTimeLimit 12 jam` | Hentikan sync yang macet setelah 12 jam. Sync yang dihentikan dilanjutkan di putaran berikutnya. |
| `-AllowStartIfOnBatteries ...` | Untuk laptop: tetap jalan walaupun tidak dicolok. |

Task ini berjalan sebagai akunmu, **selama kamu login di Windows**. Itu memang yang kita butuhkan, karena hanya akunmu yang bisa membuka `spark-key.xml`.

### 11.4 Periksa task-nya

Tunggu satu menit, lalu:

```powershell
Get-ScheduledTaskInfo -TaskName "Jalantol sync dari Spark" | Select-Object LastRunTime, LastTaskResult, NextRunTime
Get-Content "$env:LOCALAPPDATA\Programs\Jalantol\sync-spark.log" -Tail 5
```

- **`LastTaskResult` bernilai `0`** berarti sync terakhir berhasil. `1` berarti gagal; penyebabnya ada di log.
- **`NextRunTime`** menunjukkan kapan putaran berikutnya.

Kamu juga bisa melihatnya lewat GUI: tekan **Win+R**, ketik `taskschd.msc`, lalu cari **Jalantol sync dari Spark** di **Task Scheduler Library**. Kolom **Last Run Result** menampilkan `(0x0)` kalau berhasil.

Untuk menjalankan sync sekarang juga tanpa menunggu jadwal:

```powershell
Start-ScheduledTask -TaskName "Jalantol sync dari Spark"
```

---

## 12. Mengganti key

Ganti key kalau kamu curiga key-nya pernah terlihat orang lain, misalnya tertempel di chat atau ikut ter-commit ke repository, dan juga secara berkala, misalnya setiap beberapa bulan.

**Di Spark:**

```bash
printf 'JALANTOL_TOKEN=%s\n' "$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" > ~/.config/jalantol/share.env
chmod 600 ~/.config/jalantol/share.env
systemctl --user restart jalantol-share
cut -d= -f2 ~/.config/jalantol/share.env
```

Sejak `restart`, key lama langsung tidak berlaku.

**Di PC**, timpa file key-nya:

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
Read-Host "Access key Spark yang baru" -AsSecureString | Export-Clixml .\spark-key.xml
```

Sampai kamu melakukan ini, sync terjadwal di PC gagal dengan `401 Unauthorized`. Itu tanda yang baik: key lama memang sudah ditolak.

---

## 13. Menghentikan dan mencopot semuanya

**Menghentikan share sementara** (misalnya saat maintenance):

```bash
systemctl --user stop jalantol-share    # berhenti sekarang, tapi menyala lagi saat boot
systemctl --user start jalantol-share   # nyalakan lagi
```

**Mencopot dari Spark:**

```bash
systemctl --user disable --now jalantol-share
rm ~/.config/systemd/user/jalantol-share.service ~/.config/jalantol/share.env
systemctl --user daemon-reload
loginctl disable-linger "$USER"   # hanya kalau tidak ada user service lain yang butuh linger
```

**Mencopot dari PC:**

```powershell
Unregister-ScheduledTask -TaskName "Jalantol sync dari Spark" -Confirm:$false
cd "$env:LOCALAPPDATA\Programs\Jalantol"
Remove-Item .\sync-spark.ps1, .\spark-key.xml, .\sync-spark.log
```

File hasil sync di `D:\Dari-Spark` tidak disentuh.

---

## 14. Checklist keamanan

Share yang selalu hidup juga berarti share yang selalu bisa dicoba orang. Pastikan:

- [ ] Share hanya mendengarkan di alamat Tailscale (`--tailscale`), bukan di LAN atau internet. Jangan pernah meneruskan (*forward*) port 7433 di router.
- [ ] Kalau `ufw` aktif di Spark, izinkan port Jalantol hanya dari Tailscale: `sudo ufw allow in on tailscale0 to any port 7433 proto tcp`.
- [ ] `ls -l ~/.config/jalantol/share.env` menunjukkan `-rw-------`, artinya hanya akunmu yang bisa membacanya.
- [ ] Share hasil training tetap **baca saja** (tanpa `--write`). PC hanya perlu membaca.
- [ ] Key tidak pernah ditempel di chat, issue, commit, atau screenshot. Kalau terlanjur, [ganti key](#12-mengganti-key).
- [ ] Di Windows, key hanya ada di `spark-key.xml` (terenkripsi), bukan di variabel environment permanen (`setx`) atau di dalam script.
- [ ] Siapa saja anggota tailnet-mu? Semua perangkat di tailnet bisa *mencoba* menghubungi Spark. Key-lah yang menolak mereka, tapi lebih aman lagi kalau [ACL Tailscale](https://tailscale.com/kb/1018/acls) hanya mengizinkan PC-mu ke port 7433 di Spark.

---

## 15. Troubleshooting

| Gejala | Penyebab dan solusi |
| --- | --- |
| `status` menunjukkan `activating (auto-restart)` terus | `serve` gagal berulang kali. Lihat penyebabnya dengan `journalctl --user -u jalantol-share -n 20`. |
| `tailscale ip -4 failed. Check that Tailscale is connected or use --bind` di journal | Tailscale belum tersambung. Wajar beberapa detik setelah boot. Kalau terus muncul, cek `tailscale status` di Spark. |
| `use an access key of 32–128 ASCII letters and digits` di journal | Isi `share.env` salah: ada spasi, tanda kutip, atau key terlalu pendek. Buat ulang dengan perintah di Langkah 1. |
| `select an existing folder` di journal | Folder di `ExecStart=` tidak ada. Periksa ejaannya, ingat bahwa `%h` adalah home-mu. |
| `Address already in use` di journal | Share lain, misalnya yang lama di `tmux`, masih memakai port 7433. Hentikan dulu. |
| Share mati setelah kamu logout dari SSH | `enable-linger` belum aktif. Cek `loginctl show-user "$USER" -p Linger`. |
| `journalctl --user` tidak menampilkan apa-apa | Journal di sistemmu tidak menyimpan log per pengguna. Coba `journalctl _SYSTEMD_USER_UNIT=jalantol-share.service`. |
| Di PC: `401 Unauthorized: Invalid access key` | Key di `spark-key.xml` berbeda dengan `share.env`. Simpan ulang key di PC (bagian 9). |
| Di PC: `nothing is listening at 100.64.0.10:7433` | Spark menyala tapi share belum jalan. Cek `systemctl --user status jalantol-share`. |
| Di PC: `could not reach 100.64.0.10:7433. Check that the host is awake and Tailscale is connected on both machines` | Spark mati atau sedang boot, atau Tailscale di salah satu perangkat terputus. Coba `tailscale ping` ke Spark dari PC. |
| Di PC: `Import-Clixml` gagal membuka `spark-key.xml` | File dibuat di akun Windows lain atau di PC lain. Buat ulang dari akunmu sendiri. |
| Di PC: `another Jalantol sync is already running for D:\Dari-Spark` | Ada sync lain ke folder yang sama, misalnya jendela `--every` yang masih terbuka. Tutup salah satunya. |
| Task Scheduler: **Last Run Result** `(0x1)` | Sync gagal. Penyebabnya di `sync-spark.log`. |

---

## 16. Contekan perintah

**Di DGX Spark (sekali saja):**

```bash
# Key tetap
mkdir -p ~/.config/jalantol
printf 'JALANTOL_TOKEN=%s\n' "$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" > ~/.config/jalantol/share.env
chmod 600 ~/.config/jalantol/share.env

# Service (isi file: bagian 5), lalu:
systemctl --user daemon-reload
systemctl --user enable --now jalantol-share
loginctl enable-linger "$USER"

# Periksa
systemctl --user status jalantol-share
journalctl --user -u jalantol-share -n 20
cut -d= -f2 ~/.config/jalantol/share.env      # key untuk PC
```

**Di PowerShell Windows (sekali saja):**

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
Read-Host "Access key Spark" -AsSecureString | Export-Clixml .\spark-key.xml
# Buat sync-spark.ps1 (bagian 11.1), coba sekali:
powershell -NoProfile -ExecutionPolicy Bypass -File .\sync-spark.ps1; "Kode keluar: $LASTEXITCODE"
# Daftarkan ke Task Scheduler (bagian 11.3), lalu periksa:
Get-ScheduledTaskInfo -TaskName "Jalantol sync dari Spark" | Select-Object LastRunTime, LastTaskResult, NextRunTime
Get-Content .\sync-spark.log -Tail 5
```

---

Sekarang Spark boleh reboot kapan saja, PC boleh mati semalaman, dan hasil training tetap sampai di `D:\Dari-Spark` tanpa kamu sentuh. Kalau artikel ini membantu, bagikan ke teman satu lab. Kalau ada langkah yang membingungkan, kabari kami supaya bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.2; langkah-langkahnya sama untuk 0.8.1. Semua screenshot berisi output asli dari build rilis Windows 0.8.2. Supaya alamat Tailscale dan key sungguhan tidak tersebar, share "Spark" untuk screenshot dijalankan dengan build yang sama di PC Windows, berisi data demo (checkpoint acak 400 MB dan 120 MB, 2.000-an log JSON, dan 24 gambar), dengan key contoh. Dimulai ulangnya share di Spark diperagakan dengan menghentikan dan menjalankan lagi share itu. Di screenshot, alamat `127.0.0.1:7533` ditampilkan sebagai alamat contoh `100.64.0.10:7433`, dan folder kerja sebagai `D:\Dari-Spark` dan `C:\Users\nama\AppData\Local\Programs\Jalantol`. Script `sync-spark.ps1`, file key DPAPI, dan perintah pembuatan task di Task Scheduler sudah diuji di Windows 10; task-nya sendiri tidak didaftarkan di PC uji. Bagian systemd di Spark tidak di-screenshot: banner-nya mengikuti format yang dicetak program yang sama, dengan alamat dan key contoh.*
