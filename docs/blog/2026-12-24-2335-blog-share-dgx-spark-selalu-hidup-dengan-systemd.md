---
title: "Share DGX Spark yang Selalu Hidup: systemd, Key Tetap, dan Sync Otomatis dari Windows"
date: 2026-12-24 23:35
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (langkah manualnya berlaku juga untuk 0.8.1 dan 0.8.2)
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
- Share memakai **access key tetap** yang disimpan di file yang hanya bisa dibaca akunmu (`chmod 600`), dan tidak lagi dicetak ke log. Reboot tidak lagi mengganti key.
- Di Windows, **Task Scheduler** menjalankan sync setiap jam (diam-diam tanpa jendela, lengkap dengan pengaman `--max-change` opsional). Key-nya disimpan **terenkripsi oleh Windows** di Credential Manager (atau file DPAPI untuk versi lama) untuk akunmu saja, bukan sebagai teks biasa.

Semua output Windows di artikel ini **asli**, hasil menjalankan rilis resmi **Jalantol 0.8.6**. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

> 🚀 **Pakai Jalantol 0.8.5 atau 0.8.6?** Semua yang dibahas di sini cukup dilakukan dengan **tiga perintah** (atau bahkan lewat aplikasi desktop di Windows). Langsung lihat [Jalur cepat](#21-jalur-cepat-di-jalantol-086). Langkah manual di Bagian 4 sampai 11 tetap saya jelaskan supaya kamu paham apa yang terjadi di balik layar, dan untuk yang masih memakai 0.8.1 atau 0.8.2.

---

## Daftar isi

1. [Masalahnya: key baru setiap kali share dimulai](#1-masalahnya-key-baru-setiap-kali-share-dimulai)
2. [Gambaran solusinya (dan jalur cepat 3 perintah)](#2-gambaran-solusinya-dan-jalur-cepat-3-perintah)
3. [Yang perlu disiapkan](#3-yang-perlu-disiapkan)
4. [Langkah 1: Buat access key tetap di Spark](#4-langkah-1-buat-access-key-tetap-di-spark)
5. [Langkah 2: Tulis service systemd](#5-langkah-2-tulis-service-systemd)
6. [Langkah 3: Nyalakan dan periksa service-nya](#6-langkah-3-nyalakan-dan-periksa-service-nya)
7. [Langkah 4: Tetap hidup walaupun kamu logout (`enable-linger`)](#7-langkah-4-tetap-hidup-walaupun-kamu-logout-enable-linger)
8. [Langkah 5: Uji dengan reboot sungguhan](#8-langkah-5-uji-dengan-reboot-sungguhan)
9. [Langkah 6: Simpan key di Windows, terenkripsi](#9-langkah-6-simpan-key-di-windows-terenkripsi)
10. [Langkah 7a: Cara cepat, `--every` di jendela PowerShell](#10-langkah-7a-cara-cepat---every-di-jendela-powershell)
11. [Langkah 7b: Cara rapi, Task Scheduler setiap jam (manual)](#11-langkah-7b-cara-rapi-task-scheduler-setiap-jam-manual)
12. [Mengganti key](#12-mengganti-key)
13. [Menghentikan dan mencopot semuanya](#13-menghentikan-dan-mencopot-semuanya)
14. [Checklist keamanan](#14-checklist-keamanan)
15. [Troubleshooting dan kode keluar](#15-troubleshooting-dan-kode-keluar)
16. [Contekan perintah](#16-contekan-perintah)

---

## 1. Masalahnya: key baru setiap kali share dimulai

Saat `jalantol serve` dijalankan tanpa pengaturan apa pun, ia membuat access key acak baru. Ini sengaja: share sekali pakai yang kamu jalankan sebentar untuk mengirim file ke teman tidak meninggalkan key lama yang masih berlaku besok.

Untuk share yang memang ingin selalu hidup, perilaku itu malah merepotkan. Lihat apa yang terjadi pada sync otomatis di PC ketika share di Spark dimulai ulang:

![Sync --every 10 di PowerShell: putaran pertama berhasil (Sync: 0 copied, 2005 identical, 0 skipped), putaran kedua berhenti dengan 401 Unauthorized: Invalid access key, beserta saran memberi host key tetap lewat jalantol service install dan menyimpannya dengan jalantol key save HOST](images/2026-12-24-share-dgx-spark-selalu-hidup/01-sync-berhenti-kunci-baru.png)

*Putaran pertama berhasil. Di antara putaran pertama dan kedua, share di Spark dimulai ulang dan membuat key baru. Putaran kedua ditolak, dan sync berhenti dengan kode keluar `3`. Pesannya langsung menyebut dua obat permanennya (`jalantol service install` dan `jalantol key save HOST`), yang kita pasang di artikel ini. Untuk demo ini, jeda sync dipersingkat menjadi 10 detik.*

Kenapa sync tidak mencoba lagi saja? Karena mencoba lagi dengan key yang sudah ditolak tidak akan pernah berhasil. Jalantol sengaja berhenti dan memberi tahu penyebabnya, daripada mengulang tanpa akhir.

Solusinya bukan membuat sync lebih "ngotot", tapi membuat **key-nya tidak berubah**.

---

## 2. Gambaran solusinya (dan jalur cepat 3 perintah)

```text
DGX Spark (Linux)                                   PC Windows
──────────────────────────────────                  ──────────────────────────────────────
~/.config/jalantol/share.env                        Windows Credential Manager (DPAPI)
  JALANTOL_TOKEN=<key tetap>     (chmod 600)          key untuk 100.64.0.10:7433
                                                    %LOCALAPPDATA%\.jalantol\logs\
systemd --user                                        Sync-100.64.0.10-to-Dari-Spark-*.log
  jalantol-share.service
    jalantol serve ~/hasil-training --tailscale     Task Scheduler (folder Jalantol)
    + hardening (NoNewPrivileges, dll.)               "Sync 100.64.0.10 to Dari-Spark (...)"
    hidup saat boot (linger) & restart sendiri        setiap jam, tersembunyi, --quiet
           ▲                                              │
           └──────────── Tailscale (terenkripsi) ─────────┘
```

Satu prinsip yang kita pegang: **key tidak pernah ditulis sebagai teks biasa di tempat yang bisa dibaca orang lain.** Di Spark, key ada di file yang hanya bisa dibaca akunmu (`0600`), dan tidak lagi dicetak ke journal. Di Windows, key disimpan di **Windows Credential Manager** (yang memakai enkripsi DPAPI terikat ke akun dan PC-mu). Pada cara manual untuk versi lama (0.8.1–0.8.2), kita memakai file `spark-key.xml` yang juga dienkripsi DPAPI.

### 2.1 Jalur cepat di Jalantol 0.8.6

Di Jalantol 0.8.5 dan 0.8.6, semua langkah di artikel ini sudah terpasang di dalam perintah `service`, `key`, dan `sync --schedule`.

**1. Di Spark**, satu perintah membuat key tetap (`chmod 600`), menulis unit systemd (lengkap dengan hardening `NoNewPrivileges`, `RestrictSUIDSGID`, `RestrictRealtime`, `LockPersonality`), menyalakannya, dan mengaktifkan `enable-linger`:

```bash
jalantol service install ~/hasil-training
```

Outputnya seperti ini (key di bawah hanya contoh):

```text
Sharing /home/nama/hasil-training as jalantol-share.service
It starts at boot and restarts after errors. Logs: journalctl --user -u jalantol-share
Access key: 3f9a1c0e7b2d4a6f8e1b5c9d0a7e3f2b6c4d8e0a1b9f7c5d
Give it to the computers that sync from here once; on each, `jalantol key save HOST` stores it.
```

- Key hanya dicetak **sekali**, saat dibuat. Menjalankan `service install` lagi (misalnya setelah update Jalantol atau mengubah opsi) tetap mempertahankan key yang sama.
- Untuk melihat key-nya lagi: `jalantol service status --show-key`. Untuk mengecek status dan sidik jari key tanpa membocorkan key: `jalantol service status`.
- **Mau menjalankan lebih dari satu share di Spark?** Beri `--name` dan `--port` berbeda. Misalnya, share kedua untuk menerima dataset dari Windows:

  ```bash
  jalantol service install ~/datasets --name datasets --port 7434 --write
  jalantol service status --name datasets
  ```

  Tiap nama service mendapat unit systemd dan file key sendiri (`~/.config/jalantol/datasets.env`), sehingga key share baca-saja tidak bisa dipakai untuk menulis.

> ⚠️ Pastikan `jalantol` sudah terpasang di lokasi permanen seperti `/usr/local/bin/jalantol` (bukan di `~/Downloads`). Kalau dijalankan dari folder sementara, `service install` akan memperingatkan bahwa service akan rusak bila folder Downloads dibersihkan.

**2. Di PC Windows**, simpan key-nya sekali, lalu jadwalkan sync setiap jam:

```powershell
.\jalantol.exe key save 100.64.0.10
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --schedule 1h
```

*(Saran keamanan: tambahkan `--max-change 50` sebelum `--schedule 1h` — misalnya `--replace --max-change 50 --schedule 1h` — supaya kalau skrip training di Spark rusak dan menimpa sebagian besar folder sekaligus, sync terjadwal otomatis berhenti dengan kode `5` sebelum menimpa salinan sehat di PC-mu!)*

![key save 100.64.0.10: Access key (input hidden), Stored the key for 100.64.0.10:7433 in Windows Credential Manager (fingerprint 03dcd41308e1); key status menunjukkan key yang sama](images/2026-12-24-share-dgx-spark-selalu-hidup/05-key-save.png)

*`key save` meminta key tanpa menampilkannya, mengujinya ke Spark, lalu menyimpannya di Windows Credential Manager. Key yang ditolak Spark tidak disimpan. Sidik jari (`fingerprint`) bisa dicocokkan dengan `jalantol service status` di Spark tanpa memperlihatkan key-nya.*

![sync --schedule 1h: Scheduled Jalantol\Sync 100.64.0.10 to Dari-Spark (f0ddb9), every 60 min, It runs while you are signed in, hidden, dan lokasi log](images/2026-12-24-share-dgx-spark-selalu-hidup/06-schedule.png)

*`--schedule 1h` mendaftarkan task di Task Scheduler, di folder **Jalantol**. Task berjalan tanpa jendela selama kamu login, tidak pernah tumpang tindih, dibatasi `--max-time 12h` per putaran, dan sync yang terlewat karena PC tidur langsung dijalankan begitu PC bangun.*

**3. Periksa status dan log-nya kapan saja:**

![sync --schedule-status: Next Run Time, Status Ready, Last Run Time, Last sync: ok dan lokasi log; jalantol schedules menampilkan sync yang sama beserta jadwal dan hasil terakhirnya](images/2026-12-24-share-dgx-spark-selalu-hidup/07-schedule-status.png)

*`--schedule-status` menampilkan jadwal berikutnya dan hasil sync terakhir. Hasilnya dibaca dari baris `Finished:` di log, karena kolom **Last Run Result** di Task Scheduler selalu `0` untuk task tersembunyi (`conhost.exe --headless`). `jalantol schedules` menampilkan semua sync terjadwal di PC ini sekaligus.*

Seperti apa isi file log ringkas (`--quiet`) dan bagaimana tampilannya kalau Spark kebetulan sedang mati atau reboot saat jadwal tiba? Ini contoh aslinya:

![Isi log Sync-100.64.0.10-to-Dari-Spark-f0ddb9.log menampilkan satu putaran ok dan satu putaran gagal dengan Finished: exit code 2 (host unreachable), lalu --schedule-status melaporkan kegagalan tersebut](images/2026-12-24-share-dgx-spark-selalu-hidup/08-schedule-log-dan-gagal.png)

*Putaran pertama (02:26:16) menyalin 1 file baru dan selesai dengan `Finished: ok`. Putaran kedua (02:26:20) berjalan saat share Spark sedang mati, sehingga log mencatat `Finished: exit code 2 (host unreachable)` beserta penyebab persisnya — dan `--schedule-status` langsung merangkum pesan itu.*

Beberapa hal praktis soal `--schedule`:

- Butuh **Windows 10 versi 1809 atau lebih baru** (semua Windows 11 sudah memenuhi), karena task-nya disembunyikan memakai `conhost.exe --headless`.
- Nama task dan log diakhiri kode pendek 6 karakter dari path lengkap foldermu (di contoh `f0ddb9`). Jadi `D:\A\Dari-Spark` dan `E:\B\Dari-Spark` tidak akan pernah bentrok.
- Log otomatis dipangkas menjaga separuh terbarunya setiap kali melewati 1 MiB, jadi tidak pernah membengkak walau jalan berbulan-bulan. Di Windows PowerShell 5.1, baca dengan `Get-Content -Encoding utf8 FILE-LOG` supaya karakter beraksen tampil benar.
- Ingin menguji task terjadwal sekarang juga tanpa menunggu satu jam? Jalankan `Start-ScheduledTask -TaskPath "\Jalantol\" -TaskName "Sync 100.64.0.10 to Dari-Spark (f0ddb9)"` (sesuaikan nama task dari `--schedule-status`).
- `.\jalantol.exe key list` menampilkan semua key tersimpan beserta sidik jarinya.

### 2.2 Alternatif tanpa PowerShell di Windows: aplikasi desktop

Kalau sisi Spark sudah memakai `jalantol service install`, di Windows kamu bahkan tidak perlu menyentuh PowerShell. Buka `jalantol-desktop.exe` → tab **Sync a folder**, masukkan alamat `100.64.0.10`, simpan key dengan **Save key**, pilih `D:\Dari-Spark`, pilih **Copy from the share to here** + **Replace files that differ**, lalu centang **Sync every hour in the background**:

<p align="center">
  <img src="images/2026-12-24-share-dgx-spark-selalu-hidup/09-desktop-schedule.png" width="85%" alt="Tab Sync a folder di aplikasi desktop Windows dengan key tersimpan di Credential Manager dan Sync every hour in the background aktif">
</p>

*Di balik layar, centang **Sync every hour in the background** memakai mekanisme Windows Credential Manager dan Task Scheduler yang sama persis dengan `--schedule 1h`.*

> 💡 **Arah sebaliknya (Windows/Mac jadi host selalu menyala)?** Mulai 0.8.5 (dan diperbaiki clean-stop saat reinstall/uninstall di 0.8.6), `jalantol service install` juga berjalan di **Windows** (Task Scheduler saat login, `Jalantol\Share share`) dan **macOS** (`launchd` saat login). Bedanya dengan Linux systemd + linger: di Windows dan macOS share menyala selama akunmu login, sedangkan di Linux Spark bisa hidup bahkan sebelum ada yang login.

Selesai untuk jalur cepat! Bagian 4 sampai 11 di bawah menjelaskan apa yang dilakukan perintah-perintah di atas di balik layar, sekaligus langkah manual lengkap untuk Jalantol 0.8.1 dan 0.8.2 (atau kalau kamu ingin menulis unit systemd dan script PowerShell sendiri).

---

## 3. Yang perlu disiapkan

- **DGX Spark** dengan Jalantol 0.8.6 (atau minimal 0.8.1 untuk cara manual) di `/usr/local/bin/jalantol`. Cara memasangnya ada di [panduan install Jalantol di DGX Spark](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md). Cek dengan `jalantol --version`.
- **PC Windows** dengan Jalantol versi yang sama di `%LOCALAPPDATA%\Programs\Jalantol`, seperti di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
- **Tailscale** aktif di kedua perangkat, dalam satu tailnet. Catat alamat Tailscale Spark dengan `tailscale ip -4`. Di artikel ini saya memakai alamat contoh `100.64.0.10`; ganti dengan alamatmu sendiri.
- **Folder yang dibagikan**, misalnya `~/hasil-training`.
- **Kalau share lama masih jalan di `tmux`**, hentikan dulu: `tmux attach -t jalantol`, lalu **Ctrl+C**. Dua share tidak bisa memakai port yang sama.

---

## 4. Langkah 1: Buat access key tetap di Spark

> 💡 Di Jalantol 0.8.6, `jalantol service install` mengerjakan Langkah 1 sampai 4 sekaligus ([bagian 2.1](#21-jalur-cepat-di-jalantol-086)). Baca bagian ini untuk memahami cara kerjanya, atau ikuti manual kalau kamu memakai 0.8.1/0.8.2.

Jalantol membaca key dari variabel `JALANTOL_TOKEN` (atau dari file lewat `--key-file FILE` mulai 0.8.5). Kalau disetel, `serve` memakainya alih-alih membuat key acak. Kita simpan variabel itu di sebuah file:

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
After=network-online.target

[Service]
EnvironmentFile=%h/.config/jalantol/share.env
ExecStart=/usr/local/bin/jalantol serve %h/hasil-training --tailscale
# Tailscale may still be connecting at boot: try again until it is.
Restart=on-failure
RestartSec=10
# Jalantol needs no privileges; refuse to gain any.
NoNewPrivileges=yes
RestrictSUIDSGID=yes
RestrictRealtime=yes
LockPersonality=yes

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
| `NoNewPrivileges=` dkk. | Hardening aman untuk Ubuntu 24.04 (DGX OS) tanpa butuh user namespace: memastikan proses share tidak pernah bisa meningkatkan hak akses. |
| `WantedBy=default.target` | Service ikut menyala setiap kali systemd milik akunmu menyala. |

**Kenapa `Restart=on-failure` penting saat boot?** Opsi `--tailscale` menanyakan alamat Tailscale ke perintah `tailscale ip -4`. Di detik-detik pertama setelah boot, Tailscale sering belum tersambung. Di 0.8.5+, saat dijalankan tanpa terminal (seperti di systemd), `serve` otomatis **menunggu Tailscale hingga 120 detik** dulu sebelum menyerah. Kalau masih gagal, `Restart=on-failure` membuat systemd mencobanya lagi 10 detik kemudian sampai Tailscale tersambung.

**Soal berhenti dengan rapi:** sejak 0.8.5, `serve` menangani sinyal `SIGTERM` dari `systemctl stop` atau shutdown sama seperti **Ctrl+C** — memberi transfer yang sedang berjalan waktu hingga 10 detik untuk selesai. *(Kalau kamu masih memakai 0.8.1 atau 0.8.2, tambahkan `KillSignal=SIGINT` di bawah `[Service]` untuk mendapat perilaku yang sama.)*

> 💡 **Share yang bisa ditulisi (manual):** buat service kedua, misalnya `jalantol-datasets.service`, dengan `ExecStart=/usr/local/bin/jalantol serve %h/datasets --tailscale --write --port 7434` dan file key sendiri (`datasets.env`). Satu key per share: key share baca-saja tidak boleh bisa dipakai untuk menulis.

> 📝 **Opsi log file mandiri:** kalau kamu menjalankan `serve` di luar systemd (atau ingin menyimpan log terpisah), sejak 0.8.5 ada `jalantol serve ... --key-file FILE --log FILE`. File log itu otomatis dipangkas setiap jam bila melewati 1 MiB.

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

Di Jalantol 0.8.5 dan 0.8.6, karena key berasal dari `JALANTOL_TOKEN`, banner hanya mencetak **sidik jari key**, bukan key aslinya (alamat dan sidik jari di bawah contoh):

```text
Jalantol  |  read only
Folder: /home/nama/hasil-training
Open: http://100.64.0.10:7433/
Access key: set by JALANTOL_TOKEN (fingerprint 03dcd41308e1)
Press Ctrl+C to stop.
```

Jadi key tidak lagi tersimpan di journal systemd!

Kalau statusnya `activating (auto-restart)`, berarti `serve` berhenti dan sedang menunggu untuk dicoba lagi. Lihat pesan error-nya dengan `journalctl` di atas, lalu cocokkan dengan [tabel troubleshooting](#15-troubleshooting-dan-kode-keluar).

> ⚠️ **Masih memakai 0.8.1 atau 0.8.2?** Di versi lama itu, baris `Access key:` masih mencetak key aslinya ke journal, yang bisa dibaca `root` dan anggota grup `adm` atau `systemd-journal` (cek dengan `getent group adm systemd-journal`). Di Spark bersama satu lab, update ke 0.8.6 lalu [ganti key-nya](#12-mengganti-key).

Untuk menyalin key ke PC nanti, ambil langsung dari file-nya (atau `jalantol service status --show-key` kalau dipasang dengan `service install`):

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

Masukkan key dari Langkah 1 saat diminta (atau langsung jalan otomatis kalau kamu sudah `key save`). Kalau isi folder `hasil-training` muncul, berarti:

- service menyala sendiri saat boot (`enable`),
- tanpa ada yang login (`enable-linger`),
- setelah menunggu Tailscale tersambung,
- dengan key yang sama seperti sebelum reboot (`share.env`).

Kalau yang muncul `nothing is listening at 100.64.0.10:7433`, tunggu sebentar lagi lalu ulangi. Kalau tetap gagal, SSH ke Spark dan lihat `systemctl --user status jalantol-share`.

---

## 9. Langkah 6: Simpan key di Windows, terenkripsi

Sync otomatis di PC juga butuh key. Kita tidak mau mengetiknya setiap kali, tapi juga tidak mau menyimpannya sebagai teks biasa.

**Di Jalantol 0.8.5 / 0.8.6**, cukup `.\jalantol.exe key save 100.64.0.10` ([bagian 2.1](#21-jalur-cepat-di-jalantol-086)). Key masuk ke Windows Credential Manager, dan `ls`, `get`, `send` maupun `sync` memakainya otomatis selama `JALANTOL_TOKEN` tidak diisi. Cek dengan `key status`, lihat semua dengan `key list`, hapus dengan `key forget`.

**Untuk versi lama (0.8.1 atau 0.8.2)**, simpan sendiri memakai **DPAPI**, enkripsi yang terikat ke akun Windows-mu di PC ini.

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

Cara paling sederhana masih sama seperti artikel sebelumnya: biarkan satu jendela PowerShell menjalankan sync setiap jam. Kalau sudah `key save`, kamu bahkan tidak perlu menyetel `JALANTOL_TOKEN`:

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50 --every 3600
```

Bedanya, sekarang key-nya tetap. Spark boleh reboot di tengah jalan, dan sync di PC akan menunggu lalu melanjutkan sendiri:

![Sync --every 10 di Jalantol 0.8.6: putaran pertama berhasil (Sync: 0 copied, 2005 identical, 0 skipped), putaran kedua gagal karena nothing is listening, Next attempt in 30 s, lalu putaran ketiga berhasil lagi dengan key yang sama](images/2026-12-24-share-dgx-spark-selalu-hidup/02-sync-bertahan-restart.png)

*Di antara putaran pertama dan kedua, share di "Spark" dihentikan. Putaran kedua gagal dengan `nothing is listening`, dan Jalantol mencoba lagi 30 detik kemudian. Begitu share hidup kembali dengan key yang sama, putaran ketiga berhasil seperti biasa. Untuk demo ini, jedanya dipersingkat menjadi 10 detik.*

Setelah putaran yang gagal, Jalantol mencoba lagi **30 detik kemudian**, lalu jedanya berlipat dua setiap kali gagal lagi (paling lama 15 menit, atau sepanjang jeda normal kalau lebih lama). Jadi sync per jam sudah menyusul beberapa menit setelah Spark selesai reboot. *(Di 0.8.1 dan 0.8.2, sync per jam yang gagal baru dicoba lagi satu jam kemudian.)*

Kekurangan cara ini: begitu PC restart atau jendelanya tertutup, sync berhenti. Untuk sync yang benar-benar otomatis, pakai `--schedule 1h` di [bagian 2.1](#21-jalur-cepat-di-jalantol-086) atau cara manual di bawah.

---

## 11. Langkah 7b: Cara rapi, Task Scheduler setiap jam (manual)

> 💡 Di Jalantol 0.8.6, cukup pakai `--schedule 1h` ([bagian 2.1](#21-jalur-cepat-di-jalantol-086)) atau aplikasi desktop ([bagian 2.2](#22-alternatif-tanpa-powershell-di-windows-aplikasi-desktop)). Bagian ini untuk 0.8.1/0.8.2, atau kalau kamu ingin mengatur sendiri isi script PowerShell-nya.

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
4. Menghapus key dari environment dan keluar dengan kode hasil sync: `0` berarti berhasil, `2` Spark tidak bisa dihubungi, `3` key ditolak, `4` timeout, `5` dihentikan `--max-change` (lihat [daftar kode keluar lengkap](#ringkasan-kode-keluar-exit-codes)).

`--replace` membuat file yang berubah di Spark, misalnya checkpoint yang ditimpa, ikut diperbarui di PC. File yang kamu hapus di Spark **tidak** dihapus di PC.

### 11.2 Coba jalankan sendiri dulu

Sebelum dijadwalkan, pastikan script-nya jalan. Perintah di bawah menjalankannya persis seperti nanti dijalankan Task Scheduler:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\sync-spark.ps1; "Kode keluar: $LASTEXITCODE"
Get-Content .\sync-spark.log -Tail 8
```

![Menjalankan sync-spark.ps1 di Jalantol 0.8.6: Kode keluar 0, lalu log berisi Sync dimulai, ADD step-02003.json, UPDATE dan DELTA checkpoints/model-step-12000.safetensors (41.9 MB) dengan 40311723 of 41943040 bytes reused, Transferred 1.6 MB, Sync: 2 copied, dan Selesai, kode 0](images/2026-12-24-share-dgx-spark-selalu-hidup/03-script-sync-manual.png)

*Di antara dua sync, training di "Spark" menimpa checkpoint 41,9 MB dan menambah satu log. Jalantol hanya mengirim bagian yang berubah (`DELTA ... bytes reused`), **1,6 MB** saja. Kode keluar `0` artinya berhasil.*

`-ExecutionPolicy Bypass` dibutuhkan karena Windows secara bawaan menolak menjalankan file `.ps1` buatan sendiri. Opsi ini berlaku hanya untuk perintah itu, tidak mengubah pengaturan Windows.

Sekarang coba juga saat Spark tidak bisa dihubungi, supaya kamu tahu seperti apa kegagalan di log:

![Menjalankan sync-spark.ps1 saat share mati: Kode keluar 2, dan log berisi Error: nothing is listening at 100.64.0.10:7433 lalu Selesai, kode 2](images/2026-12-24-share-dgx-spark-selalu-hidup/04-script-sync-gagal.png)

*Share di "Spark" sedang mati. Script keluar dengan **kode `2`** (host tidak bisa dihubungi), dan penyebabnya tercatat di log. Task Scheduler akan mencobanya lagi satu jam kemudian.*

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
| `-WindowStyle Hidden` | Jendela PowerShell disembunyikan. Kadang masih berkedip sekejap saat task mulai. (Task buatan `--schedule` memakai `conhost.exe --headless`, jadi tidak berkedip sama sekali.) |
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

- **`LastTaskResult` bernilai `0`** berarti sync terakhir berhasil. Nilai selain `0` (seperti `2` untuk host tidak terjangkau, `3` untuk key ditolak, atau `1` untuk error lain) berarti gagal; penyebab pastinya ada di `sync-spark.log`.
- **`NextRunTime`** menunjukkan kapan putaran berikutnya.

Kamu juga bisa melihatnya lewat GUI: tekan **Win+R**, ketik `taskschd.msc`, lalu cari **Jalantol sync dari Spark** di **Task Scheduler Library**. Kolom **Last Run Result** menampilkan `(0x0)` kalau berhasil.

Untuk menjalankan sync sekarang juga tanpa menunggu jadwal:

```powershell
Start-ScheduledTask -TaskName "Jalantol sync dari Spark"
```

---

## 12. Mengganti key

Ganti key kalau kamu curiga key-nya pernah terlihat orang lain, misalnya tertempel di chat atau ikut ter-commit ke repository, dan juga secara berkala, misalnya setiap beberapa bulan.

**Di Spark (cara `service install`):**

```bash
jalantol service install ~/hasil-training --new-key
```

Key baru dicetak sekali, dan service langsung dimulai ulang dengan key itu. Key lama seketika tidak berlaku. *(Untuk share bernama lain, tambahkan `--name datasets --port 7434 --write` sesuai pengaturan awalnya.)*

**Di Spark (cara manual):**

```bash
printf 'JALANTOL_TOKEN=%s\n' "$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')" > ~/.config/jalantol/share.env
chmod 600 ~/.config/jalantol/share.env
systemctl --user restart jalantol-share
cut -d= -f2 ~/.config/jalantol/share.env
```

**Di PC Windows**, simpan key baru:

```powershell
.\jalantol.exe key save 100.64.0.10
```

*(Untuk cara manual DPAPI di 0.8.1/0.8.2:)*

```powershell
cd "$env:LOCALAPPDATA\Programs\Jalantol"
Read-Host "Access key Spark yang baru" -AsSecureString | Export-Clixml .\spark-key.xml
```

Sampai kamu memperbarui key di PC, sync terjadwal akan gagal dengan `401 Unauthorized` (kode keluar `3`). Itu tanda yang baik: key lama memang sudah ditolak.

---

## 13. Menghentikan dan mencopot semuanya

**Menghentikan share sementara** (misalnya saat maintenance):

```bash
systemctl --user stop jalantol-share    # berhenti sekarang, tapi menyala lagi saat boot
systemctl --user start jalantol-share   # nyalakan lagi
```

**Mencopot (cara `service` + `--schedule`):**

Di Spark:

```bash
jalantol service uninstall              # tambahkan --name NAMA kalau bukan default
```

Di PC Windows:

```powershell
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --unschedule
.\jalantol.exe key forget 100.64.0.10
```

**Mencopot (cara manual):**

Di Spark:

```bash
systemctl --user disable --now jalantol-share
rm ~/.config/systemd/user/jalantol-share.service ~/.config/jalantol/share.env
systemctl --user daemon-reload
loginctl disable-linger "$USER"   # hanya kalau tidak ada user service lain yang butuh linger
```

Di PC Windows:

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
- [ ] Share hasil training tetap **baca saja** (tanpa `--write`). PC hanya perlu membaca. Kalau butuh share tulis untuk dataset, pisahkan folder, port, dan key-nya.
- [ ] Key tidak pernah ditempel di chat, issue, commit, atau screenshot. Kalau terlanjur, [ganti key](#12-mengganti-key).
- [ ] Di Windows, key hanya tersimpan di **Windows Credential Manager** (`jalantol key save`) atau file DPAPI `spark-key.xml`, bukan di variabel environment permanen (`setx`) atau teks biasa di dalam script.
- [ ] Untuk sync otomatis yang memakai `--replace`, pertimbangkan menambahkan `--max-change 50` supaya bug atau ransomware di Spark tidak diam-diam menimpa seluruh salinan di PC.
- [ ] Siapa saja anggota tailnet-mu? Semua perangkat di tailnet bisa *mencoba* menghubungi Spark. Key-lah yang menolak mereka, tapi lebih aman lagi kalau [ACL Tailscale](https://tailscale.com/kb/1018/acls) hanya mengizinkan PC-mu ke port 7433 di Spark.

---

## 15. Troubleshooting dan kode keluar

### Masalah yang sering muncul

| Gejala | Penyebab dan solusi |
| --- | --- |
| `status` menunjukkan `activating (auto-restart)` terus | `serve` gagal berulang kali. Lihat penyebabnya dengan `journalctl --user -u jalantol-share -n 20`. |
| `tailscale ip -4 failed. Check that Tailscale is connected or use --bind` di journal | Tailscale belum tersambung. Wajar beberapa detik setelah boot (di 0.8.5+ `serve` menunggu hingga 120 detik dulu). Kalau terus muncul, cek `tailscale status` di Spark. |
| `use an access key of 32–128 ASCII letters and digits` di journal | Isi `share.env` salah: ada spasi, tanda kutip, atau key terlalu pendek. Buat ulang dengan `jalantol service install ... --new-key` atau perintah di Langkah 1. |
| `select an existing folder` di journal | Folder di `ExecStart=` tidak ada. Periksa ejaannya, ingat bahwa `%h` adalah home-mu. |
| `Address already in use` di journal | Share lain, misalnya yang lama di `tmux`, masih memakai port 7433. Hentikan dulu. |
| Share mati setelah kamu logout dari SSH | `enable-linger` belum aktif. Cek `loginctl show-user "$USER" -p Linger`. |
| `journalctl --user` tidak menampilkan apa-apa | Journal di sistemmu tidak menyimpan log per pengguna. Coba `journalctl _SYSTEMD_USER_UNIT=jalantol-share.service`. |
| Di PC: `401 Unauthorized: Invalid access key` (kode keluar `3`) | Key yang tersimpan di PC berbeda dengan `share.env`. Simpan ulang key di PC (`jalantol key save 100.64.0.10`). Cocokkan sidik jarinya: `key status` di PC dan `jalantol service status` di Spark. |
| `--schedule-status` menulis `Last sync: exit code 2 (host unreachable)` | Spark mati, sedang reboot, atau Tailscale terputus saat itu. Biasanya pulih sendiri di putaran berikutnya. |
| `--schedule` menolak dengan `store the key for … first` | Task terjadwal butuh key yang tersimpan. Jalankan `.\jalantol.exe key save 100.64.0.10` dulu. |
| `--schedule-status` menulis `Last sync: exit code 4 (stopped by --max-time)` | Satu putaran sync lebih dari 12 jam. File yang sedang diunduh diselesaikan dulu sebelum berhenti, dan putaran berikutnya melanjutkan sisanya. |
| `--schedule-status` menulis `Last sync: exit code 5 (stopped by --max-change)` | Perubahan di Spark melebihi batas `--max-change`. Periksa dulu dengan `--dry-run`; kalau memang disengaja, jalankan satu putaran manual tanpa `--max-change`. |
| `key save` gagal dengan `could not store the key` | Komputer ini tidak punya credential store. Di Linux, Jalantol otomatis menyimpannya di `~/.config/jalantol/keys/` (folder `700`, file `600`). Di sistem lain, pakai `JALANTOL_TOKEN`. |
| Di PC: `nothing is listening at 100.64.0.10:7433` | Spark menyala tapi share belum jalan. Cek `systemctl --user status jalantol-share`. |
| Di PC: `could not reach 100.64.0.10:7433...` | Spark mati atau sedang boot, atau Tailscale di salah satu perangkat terputus. Coba `tailscale ping 100.64.0.10` dari PC. |
| Di PC: `Import-Clixml` gagal membuka `spark-key.xml` | File dibuat di akun Windows lain atau di PC lain. Buat ulang dari akunmu sendiri. |
| Di PC: `another Jalantol sync is already running for D:\Dari-Spark` | Ada sync lain ke folder yang sama, misalnya jendela `--every` yang masih terbuka. Tutup salah satunya. |
| Task Scheduler: **Last Run Result** selalu `(0x0)` padahal sync gagal | Wajar untuk task buatan `--schedule` karena berjalan lewat `conhost.exe --headless`. Selalu cek hasil sebenarnya lewat `--schedule-status` atau baca log-nya. *(Pada script manual `sync-spark.ps1`, kode gagal muncul langsung di Last Run Result.)* |

### Ringkasan kode keluar (exit codes)

| Kode | Arti di `--schedule-status` / log | Tindakan |
| --- | --- | --- |
| `0` | `ok` | Berhasil. |
| `1` | `failed` | Cek pesan error di log (disk penuh, izin folder, dsb.). |
| `2` | `host unreachable` | Spark mati, reboot, atau Tailscale terputus. Biasanya sembuh sendiri di putaran berikutnya. |
| `3` | `access key refused` | Key berubah di Spark. Jalankan `jalantol key save HOST` dengan key terbaru. |
| `4` | `stopped by --max-time` | Melebihi batas waktu (default 12 jam untuk `--schedule`). Putaran berikutnya melanjutkan. |
| `5` | `stopped by --max-change` | Perubahan terlalu besar; periksa dengan `--dry-run` sebelum mengizinkan. |
| `6` | `needs attention` | Khusus `jalantol drive status --check` (backup Drive perlu perhatian). |
| `7` | `conflicts to resolve` | Khusus `--two-way`: ada konflik yang perlu diselesaikan dengan `--keep-local` / `--keep-remote`. |

---

## 16. Contekan perintah

**Jalur cepat Jalantol 0.8.6:**

```bash
# Di Spark
jalantol service install ~/hasil-training                     # key dicetak sekali
jalantol service status                                       # jalan? folder? sidik jari key
jalantol service install ~/datasets --name datasets --port 7434 --write  # opsional: share kedua
```

```powershell
# Di PC Windows
.\jalantol.exe key save 100.64.0.10
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --replace --max-change 50 --schedule 1h
.\jalantol.exe sync 100.64.0.10 D:\Dari-Spark --schedule-status
.\jalantol.exe schedules
```

**Cara manual, di DGX Spark (sekali saja):**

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

**Cara manual, di PowerShell Windows (sekali saja):**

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

*Ditulis untuk Jalantol 0.8.6; langkah manualnya juga berlaku untuk 0.8.1 dan 0.8.2. Semua screenshot terminal (`01`–`08`) berisi output asli dari build rilis resmi Jalantol 0.8.6 untuk Windows. Supaya alamat Tailscale dan key sungguhan tidak tersebar, share "Spark" untuk screenshot dijalankan dengan build yang sama di `127.0.0.1:7533`, berisi data demo (checkpoint acak 40 MiB dan 12 MiB, serta 2.002 log JSON), dengan key contoh. Dimulai ulangnya share di Spark diperagakan dengan menghentikan dan menjalankan lagi share itu. Di screenshot, alamat `127.0.0.1:7533` ditampilkan sebagai `100.64.0.10:7433`, dan folder kerja sebagai `D:\Dari-Spark` dan `C:\Users\nama\...`. `key save`, `--schedule`, `--schedule-status`, dan pembacaan log dijalankan sungguhan terhadap Windows Credential Manager dan Task Scheduler, lalu task, log, dan key-nya dihapus lagi. Screenshot desktop (`09`) adalah halaman `web/drive/sync.html` versi 0.8.6 dengan status jadwal dari uji yang sama. Bagian systemd di Spark tidak di-screenshot: output `service install` dan banner-nya mengikuti teks yang dicetak program, dengan alamat dan key contoh. Screenshot dibuat dengan `scripts/docs/spark-share-shots.cjs`.*
