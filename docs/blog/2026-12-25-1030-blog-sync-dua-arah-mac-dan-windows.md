---
title: "Sync Dua Arah Mac dan Windows Tanpa Drama: Konflik, File yang Dihapus, dan --dry-run"
date: 2026-12-25 10:30
author: Tim pengembang Jalantol
version: Jalantol 0.8.4; bagian 🆕 untuk 0.8.5
tags: [tutorial, macos, windows, sync, two-way, tailscale, konflik]
---

# Sync Dua Arah Mac dan Windows Tanpa Drama: Konflik, File yang Dihapus, dan `--dry-run`

Halo lagi, teman-teman komunitas! 👋

Ini skenario yang mungkin kamu alami setiap minggu:

> Di kantor, saya mengerjakan laporan dan anggaran di **PC Windows**. Di kereta dan di rumah, saya melanjutkannya di **MacBook**. Saya ingin satu folder proyek yang **sama di kedua mesin**, tanpa flashdisk dan tanpa mengunggah semuanya ke cloud dulu.

Di [panduan sync DGX Spark](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md) kita memakai `sync` satu arah: satu mesin membagikan, mesin lain mengambil. Kali ini kedua mesin sama-sama mengedit, jadi kita pakai **`--two-way`**. Mode ini paling berguna, tapi juga yang paling sering disalahpahami. Tiga pertanyaan yang selalu muncul:

- *Kalau saya menghapus file di Mac, apakah ikut terhapus di PC?* (Tidak. Ada alasannya.)
- *Kalau saya dan PC mengedit file yang sama, versi siapa yang menang?* (Tidak ada. Kamu yang memutuskan.)
- *Bagaimana saya tahu apa yang akan terjadi sebelum terjadi?* (`--dry-run`.)

Artikel ini menjawab ketiganya dengan contoh nyata, termasuk cara menyelesaikan konflik dan pengaman supaya folder yang rusak tidak ikut tersebar.

Semua output di artikel ini **asli**, hasil menjalankan build rilis 0.8.4. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

---

## Daftar isi

1. [Gambaran besarnya](#1-gambaran-besarnya)
2. [Yang perlu disiapkan](#2-yang-perlu-disiapkan)
3. [Langkah 1: Bagikan folder proyek dari PC Windows](#3-langkah-1-bagikan-folder-proyek-dari-pc-windows)
4. [Langkah 2: Simpan key di Mac](#4-langkah-2-simpan-key-di-mac)
5. [Langkah 3: Lihat rencananya dulu dengan `--dry-run`](#5-langkah-3-lihat-rencananya-dulu-dengan---dry-run)
6. [Langkah 4: Sync dua arah yang pertama](#6-langkah-4-sync-dua-arah-yang-pertama)
7. [Edit di dua mesin, satu perintah](#7-edit-di-dua-mesin-satu-perintah)
8. [File yang dihapus kembali lagi](#8-file-yang-dihapus-kembali-lagi)
9. [Saat kedua mesin mengedit file yang sama: konflik](#9-saat-kedua-mesin-mengedit-file-yang-sama-konflik)
10. [Menyelesaikan konflik](#10-menyelesaikan-konflik)
11. [Pengaman dari folder yang rusak: `--max-change`](#11-pengaman-dari-folder-yang-rusak---max-change)
12. [Sync otomatis](#12-sync-otomatis)
13. [Aturan main supaya tidak ada drama](#13-aturan-main-supaya-tidak-ada-drama)
14. [Troubleshooting](#14-troubleshooting)
15. [Contekan perintah](#15-contekan-perintah)

---

## 1. Gambaran besarnya

Sama seperti sync biasa, ada dua peran:

- **Host** membagikan folder dengan `jalantol serve`. Di artikel ini host-nya **PC Windows**, dengan folder `D:\Proyek`.
- **Client** menjalankan `jalantol sync`. Di artikel ini client-nya **MacBook**, dengan folder `~/Proyek`.

```mermaid
flowchart LR
    A["PC Windows (host)<br/>jalantol serve D:\Proyek --tailscale --write"] <-- "Tailscale (terenkripsi)" --> B["MacBook (client)<br/>jalantol sync 100.64.0.10 ~/Proyek --two-way"]
```

Kenapa Mac yang menjadi client? Karena laptop yang **datang dan pergi**: setiap kali MacBook tersambung, ia menjalankan sync dan mengejar ketinggalan. PC di kantor cukup menyala dan membagikan foldernya. Peran sebaliknya juga bisa (Mac membagikan, PC menjalankan sync). Yang penting, **sync dua arah selalu dijalankan dari client yang sama**.

Lima aturan `--two-way` yang perlu kamu pegang sejak awal:

1. **Jalantol mengingat versi terakhir yang disepakati.** Setelah setiap sync yang berhasil, client mencatat sidik jari SHA-256 tiap file. Dari catatan itu Jalantol tahu sisi mana yang berubah.
2. **Edit di satu sisi menggantikan salinan yang tidak berubah di sisi lain.** Kamu mengedit di Mac, PC tidak menyentuh file itu: versi Mac dikirim ke PC, dan sebaliknya.
3. **File yang hanya ada di satu sisi disalin ke sisi lain.**
4. **Penghapusan tidak pernah ikut disalin.** Ini disengaja. Penjelasannya di [bagian 8](#8-file-yang-dihapus-kembali-lagi).
5. **Kalau kedua sisi mengedit file yang sama secara berbeda, itu konflik.** Jalantol membiarkan **kedua versi apa adanya**, file lain tetap disinkronkan, lalu kamu yang memutuskan.

---

## 2. Yang perlu disiapkan

- **PC Windows dengan Jalantol 0.8.4.** Kalau belum, ikuti [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md). Contoh di sini menganggap `jalantol` sudah ada di PATH. Kalau belum, pakai `.\jalantol.exe` dari foldernya.
- **MacBook dengan Jalantol 0.8.4.** Ikuti [panduan install Mac](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md) sampai `jalantol --version` jalan dari folder mana pun.
- **Tailscale aktif di kedua mesin**, dengan akun yang sama. Di artikel ini alamat Tailscale PC adalah `100.64.0.10`. Ganti dengan alamat PC kamu (`tailscale ip -4` di PC).
- **Cadangan folder proyek** sebelum sync dua arah pertama. Salin `D:\Proyek` ke tempat lain, atau pastikan sudah ada di [backup Google Drive](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md). Sync dua arah menulis di **kedua** mesin, jadi kesalahan juga bisa terjadi di kedua mesin.

---

## 3. Langkah 1: Bagikan folder proyek dari PC Windows

Sync dua arah **menulis** ke host, jadi share-nya harus dimulai dengan `--write`. Di PowerShell PC:

```powershell
jalantol serve D:\Proyek --tailscale --write
```

Jalantol mencetak beberapa baris:

```text
Jalantol  |  read + write
Folder: D:\Proyek
Open: http://100.64.0.10:7433/
Access key: ...
Press Ctrl+C to stop.
```

- **`read + write`** memastikan share ini boleh menerima file. Tanpa `--write`, sync dua arah berhenti dengan `read-only share`.
- **`Access key`** adalah kunci share ini. Perlakukan seperti password. Setiap kali `serve` dijalankan ulang, kuncinya berganti.

Biarkan jendela PowerShell ini terbuka selama kamu ingin Mac bisa sync.

> 🆕 **Rilis 0.8.5:** `jalantol service install D:\Proyek --write` menjalankan share ini sendiri lewat Task Scheduler, setiap kali kamu masuk ke Windows, dengan **key yang tetap**. Key-nya dicetak sekali; simpan di Mac dengan `key save`, dan kamu tidak perlu menyimpannya lagi setelah PC restart. `jalantol service status` menampilkan keadaannya, `jalantol service uninstall` menghapusnya. PC tetap bangun selama tersambung ke listrik. Laptop yang memakai baterai hanya tetap bangun selama share dipakai, ditambah 5 menit. Lebih suka tanpa terminal? Aplikasi desktop bisa membagikan folder dengan dua klik. Lihat [Bagikan Folder dalam Dua Klik](2026-12-25-0230-blog-bagikan-folder-dua-klik-aplikasi-desktop.md), dan centang **Allow uploads and replacements** supaya share-nya bisa ditulis.

> ⚠️ **Bagikan folder proyek saja**, bukan seluruh `D:\` atau folder Documents. Sync dua arah menyamakan **seluruh** isi share, termasuk subfolder.

---

## 4. Langkah 2: Simpan key di Mac

Di Terminal Mac, simpan key share itu sekali ke **macOS Keychain**:

```bash
jalantol key save 100.64.0.10
```

Jalantol menanyakan key (tidak tampil saat diketik), mencobanya ke share, lalu menyimpannya. Sejak itu `ls`, `get`, `send`, dan `sync` ke `100.64.0.10` memakainya otomatis, termasuk sync terjadwal di [bagian 12](#12-sync-otomatis).

Kalau share di PC dijalankan ulang, key-nya berganti dan sync akan menolak dengan `Invalid access key`. Jalankan `jalantol key save 100.64.0.10` lagi dengan key yang baru.

> ℹ️ **Kenapa alamat `100.x` dan bukan nama PC?** Riwayat sync dua arah dicatat per alamat host, port, dan folder share. Kalau hari ini kamu menulis `100.64.0.10` dan besok `kantor-pc`, Jalantol menganggapnya pasangan baru dan mulai membandingkan dari awal. Pilih satu, lalu pakai terus. Di 0.8.4, sync terjadwal di Mac juga hanya bisa memakai alamat `100.x`.
>
> 🆕 Rilis 0.8.5 mencatat riwayat per **share** (komputer dan foldernya), bukan per alamat yang kamu ketik. `kantor-pc` dan `100.64.0.10` lalu berbagi satu riwayat, dan sync terjadwal juga bisa memakai nama.

---

## 5. Langkah 3: Lihat rencananya dulu dengan `--dry-run`

Di PC ada laporan, anggaran, dan file desain. Di Mac sudah ada satu catatan, `ide-baru.md`, yang belum pernah ada di PC. Sebelum menyentuh apa pun, minta rencananya:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --dry-run
```

![Output sync --two-way --dry-run: enam baris GET untuk file dari PC, satu baris SEND ide-baru.md, dan ringkasan Plan: 1 send, 6 receive, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/01-dry-run.png)

*Rencana saja: belum ada satu file pun yang ditulis.*

Cara membacanya:

| Baris | Artinya |
| --- | --- |
| `GET  ...` | File akan **diambil dari PC** ke Mac. |
| `SEND  ...` | File akan **dikirim dari Mac** ke PC. |
| `CONFLICT  ...` | Kedua sisi berbeda dan Jalantol tidak akan memilih. Lihat [bagian 9](#9-saat-kedua-mesin-mengedit-file-yang-sama-konflik). |
| `Plan: 1 send, 6 receive, 0 conflicts` | Ringkasannya. |

`--dry-run` tidak mengubah file dan tidak mengubah riwayat sync. Biasakan menjalankannya setiap kali kamu ragu, terutama **sebelum sync dua arah pertama** dan setelah lama tidak sync.

---

## 6. Langkah 4: Sync dua arah yang pertama

Rencananya masuk akal? Jalankan tanpa `--dry-run`:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way
```

![Sync pertama: enam file GET, satu SEND, Transferred 3.1 MB, Sync: 1 send, 6 receive, 0 conflicts. Sync kedua: 0 send, 0 receive, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/02-sync-pertama.png)

*Sync pertama menyamakan kedua folder. Sync kedua tidak menemukan apa-apa untuk dikerjakan.*

Sekarang kedua mesin punya tujuh file yang sama, dan Jalantol sudah mencatat versi yang disepakati. Setiap file diperiksa dengan SHA-256 dan ditulis dulu di sebelah tujuannya, baru dipindahkan ke tempatnya. File yang gagal di tengah jalan tidak pernah menggantikan file yang bagus.

Kalau kamu membuka `~/Proyek` di Terminal dengan `ls -a`, ada beberapa file baru yang diawali `.jalantol-`. Di situlah riwayat dan cache sidik jari file disimpan. **Jangan dihapus.** Tanpa file itu, sync berikutnya mulai membandingkan dari awal, dan setiap file yang kebetulan berbeda di kedua sisi menjadi konflik. Jalantol sendiri tidak pernah menyinkronkan file yang diawali titik, jadi file-file ini (dan `.DS_Store` buatan Finder) tidak ikut ke PC.

> 🆕 **Rilis 0.8.5** menyimpan riwayat ini di folder data Jalantol (`~/Library/Application Support/jalantol/sync`), bukan di `~/Proyek`. Folder proyekmu jadi bersih, dan iCloud Drive atau backup yang menyalin `~/Proyek` tidak ikut menyalin riwayatnya. File `.jalantol-` lama dipindahkan otomatis saat sync pertama dengan versi baru.

---

## 7. Edit di dua mesin, satu perintah

Sehari kemudian:

- di **PC**, anggaran diperbarui di Excel (`Laporan/anggaran-2027.xlsx`),
- di **Mac**, satu baris ditambahkan ke `catatan-rapat.md`.

Satu perintah membereskan keduanya:

![echo menambah satu baris ke catatan-rapat.md, lalu sync: GET Laporan/anggaran-2027.xlsx, SEND catatan-rapat.md, Sync: 1 send, 1 receive, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/03-edit-dua-sisi.png)

*Anggaran baru turun ke Mac, catatan rapat naik ke PC.*

Ini aturan nomor 2 dari [bagian 1](#1-gambaran-besarnya): Jalantol tahu anggaran di Mac **tidak berubah** sejak sync terakhir, jadi versi PC boleh menggantikannya. Begitu juga catatan rapat di PC.

> 💡 **Tutup file sebelum sync.** File yang sedang ditulis program lain (misalnya dokumen yang masih terbuka dan baru disimpan setengah) dilaporkan sebagai tidak terbaca dan dilewati. Tidak berbahaya, tapi file itu baru tersinkron di sync berikutnya.

---

## 8. File yang dihapus kembali lagi

Logo lama sudah tidak dipakai, jadi kamu menghapusnya di Mac. Lalu sync:

![rm ~/Proyek/Desain/logo-lama.png, lalu sync: GET Desain/logo-lama.png. ls menunjukkan logo-lama.png ada lagi](images/2026-12-25-sync-dua-arah-mac-dan-windows/04-hapus-kembali.png)

*`logo-lama.png` kembali lagi, karena PC masih punya salinannya.*

Ini bukan bug. **Jalantol tidak pernah menyebarkan penghapusan**, di mode mana pun. Bagi Jalantol, "file ada di PC tapi tidak ada di Mac" selalu berarti "salin ke Mac". Alasannya sederhana: penghapusan yang ikut tersebar adalah cara tercepat kehilangan data. Salah hapus di satu mesin, laptop dicuri, atau ransomware yang menghapus file asli setelah mengenkripsinya, semuanya akan ikut menghapus salinan yang sehat di mesin lain. Dengan aturan ini, salinan yang sehat selalu selamat.

Jadi, **untuk benar-benar menghapus file, hapus di kedua mesin**:

1. Hapus di Mac (`rm`, atau pindahkan ke Trash di Finder).
2. Hapus file yang sama di PC (File Explorer, atau `Remove-Item` di PowerShell).
3. Jalankan sync. Tidak ada yang kembali.

Hal yang sama berlaku untuk **mengganti nama** dan **memindahkan** file. Setelah kamu mengganti nama di Mac, sync mengirim nama baru ke PC, tetapi nama lama juga kembali dari PC. Hapus nama lama di kedua mesin.

> 🗑️ **Bagaimana kalau saya lupa?** Tidak ada yang hilang: paling buruk, ada file lama yang muncul lagi. Itu jauh lebih mudah diperbaiki daripada file yang hilang di kedua mesin.

### 🆕 Rilis 0.8.5: `--delete`

Rilis 0.8.5 menjelaskan sendiri kenapa file kembali: `GET  Desain/logo-lama.png  (deleted here; deletions are not synced without --delete)`. Kalau kamu memang ingin penghapusan ikut tersinkron, tambahkan **`--delete`**:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --delete --dry-run
jalantol sync 100.64.0.10 ~/Proyek --two-way --delete
```

File yang kamu hapus di satu mesin, dan **tidak diubah** di mesin lain sejak sync terakhir, tidak dihapus permanen di mesin lain. File itu **dipindahkan ke folder `.jalantol-trash/TANGGAL/`** di sana (`DELETE  Desain/logo-lama.png  (deleted here; moved to the trash on the share)`). Folder itu diawali titik, jadi tidak pernah ikut tersinkron, dan kamu bisa mengambil file dari situ kalau ternyata masih perlu. Kosongkan sendiri sesekali.

- Kalau mesin lain **mengedit** file itu, editnya menang: file itu kembali, tidak dihapus.
- Mengganti nama juga ikut tersinkron: nama baru dikirim, nama lama masuk trash.
- Penghapusan ikut dihitung oleh `--max-change` ([bagian 11](#11-pengaman-dari-folder-yang-rusak---max-change)). Ransomware yang menghapus file asli tetap tertahan.
- Jalantol di **PC juga harus versi baru**, karena PC-lah yang memindahkan filenya ke trash.

Contohnya, logo lama dihapus di PC. Di Mac, sync dengan `--delete` memindahkan salinan Mac ke trash, dan `jalantol trash list` menunjukkan isinya:

![sync --two-way --delete: DELETE Desain/logo-lama.png (deleted on the share; moved to the trash here), Sync: 0 sent, 0 received, 1 deleted, 0 conflicts. jalantol trash list menampilkan file itu dengan ukurannya](images/2026-12-25-sync-dua-arah-mac-dan-windows/10-delete.png)

*Dihapus di PC, dipindahkan ke trash di Mac. Tidak ada yang hilang permanen.*

Finder menyembunyikan folder yang diawali titik, jadi `.jalantol-trash` tidak terlihat (tekan **⌘ Shift .** untuk menampilkannya). Lebih mudah lewat Terminal:

```bash
jalantol trash list ~/Proyek                            # isi trash, hari terbaru dulu
jalantol trash restore ~/Proyek Desain/logo-lama.png    # kembalikan; sync berikutnya mengirimnya lagi
jalantol trash empty ~/Proyek                           # kosongkan permanen
```

Isi trash yang sudah **30 hari** dihapus sendiri: di PC saat share berjalan, di Mac setelah sync dengan `--delete`. Perintah `jalantol trash` dijalankan di komputer yang menyimpan trash itu. Untuk trash di PC, jalankan di PowerShell PC, misalnya `jalantol trash list D:\Proyek`.

---

## 9. Saat kedua mesin mengedit file yang sama: konflik

Pagi ini rekan di kantor menambahkan rencana tahap 2 ke `catatan-rapat.md` di PC. Di kereta, sebelum sync, kamu menambahkan rencana tahap 3 ke file yang sama di Mac. Sekarang ada **dua versi berbeda** dari satu file, dan keduanya berubah sejak sync terakhir:

![echo menambah baris tahap 3 di Mac, lalu sync: CONFLICT catatan-rapat.md (both versions kept), Sync: 0 send, 0 receive, 1 conflicts, Error: resolve conflicts by making both versions identical, then sync again. echo $? menampilkan 1](images/2026-12-25-sync-dua-arah-mac-dan-windows/05-konflik.png)

*Konflik: kedua versi dibiarkan apa adanya, dan sync berakhir dengan kode keluar 1.*

> 🆕 Rilis 0.8.5 memakai kode keluar **7** khusus untuk konflik, dan `--schedule-status` menulis `conflicts to resolve`. Sync terjadwal yang tertahan konflik jadi bisa dibedakan dari PC yang sedang mati.

Yang terjadi:

- **Tidak ada yang ditimpa.** Versi PC tetap di PC, versi Mac tetap di Mac.
- **File lain tetap disinkronkan.** Kalau ada perubahan lain, perubahan itu tetap dikirim dan diambil. Hanya file yang konflik yang ditahan.
- **Sync dianggap gagal** (kode keluar `1`), supaya kamu tahu ada yang perlu diputuskan. Selama konflik belum selesai, setiap sync berikutnya melaporkan konflik yang sama.

Kenapa Jalantol tidak memakai versi yang paling baru saja? Karena "paling baru" belum tentu "paling benar". Di contoh ini, kedua versi berisi pekerjaan yang ingin kamu simpan. Kalau salah satunya dipilih otomatis, satu tahap rencana hilang tanpa pemberitahuan.

Konflik juga dilaporkan **sebelum apa pun disalin** untuk dua nama yang hanya berbeda huruf besar-kecil, misalnya `Foto.jpg` dan `foto.jpg`. Mac dan Windows sama-sama menganggap keduanya nama yang sama, jadi salah satunya harus diganti namanya dulu.

---

## 10. Menyelesaikan konflik

Pesan errornya sudah memberi tahu caranya: **buat kedua versi identik, lalu sync lagi.** Ada dua cara yang praktis.

### 10.1 Cara A: simpan kedua versi, gabungkan dengan tenang

Cara paling aman saat kamu belum tahu isi versi PC. Ganti nama versi Mac, lalu sync:

```bash
mv ~/Proyek/catatan-rapat.md ~/Proyek/"catatan-rapat (Mac).md"
jalantol sync 100.64.0.10 ~/Proyek --two-way
```

![mv catatan-rapat.md menjadi catatan-rapat (Mac).md, lalu sync: SEND catatan-rapat (Mac).md, GET catatan-rapat.md, 0 conflicts. ls menunjukkan kedua file](images/2026-12-25-sync-dua-arah-mac-dan-windows/06-simpan-dua-versi.png)

*Versi Mac dikirim dengan nama baru, versi PC turun dengan nama aslinya. Konflik selesai, dan tidak ada yang hilang.*

Sekarang kedua mesin punya **kedua versi**. Buka keduanya, gabungkan isinya ke `catatan-rapat.md`, lalu:

1. Hapus `catatan-rapat (Mac).md` di **kedua** mesin (ingat [bagian 8](#8-file-yang-dihapus-kembali-lagi): kalau hanya dihapus di Mac, file itu kembali dari PC).
2. Jalankan sync. Versi gabungan dikirim ke PC sebagai edit biasa.

Cara ini cocok untuk dokumen teks, catatan, dan file yang bisa digabungkan. Untuk file Office, Word dan Excel juga punya fitur *Compare* untuk membandingkan dua versi.

### 10.2 Cara B: pilih salah satu versi

Kalau kamu sudah tahu versi mana yang benar, salin versi itu ke sisi lain dengan sync **satu arah** dan `--replace`. Contohnya, konflik di `Laporan/laporan-akhir.docx`, dan versi Mac (yang sudah kamu gabungkan) yang benar:

```bash
jalantol sync 100.64.0.10 ~/Proyek --push --replace --dry-run
jalantol sync 100.64.0.10 ~/Proyek --push --replace
jalantol sync 100.64.0.10 ~/Proyek --two-way
```

![sync --push --replace --dry-run merencanakan UPDATE Laporan/laporan-akhir.docx saja (1 planned, 6 identical). Sync sungguhan menyalin 1 file, lalu sync --two-way: 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/07-pilih-versi-mac.png)

*Versi Mac menggantikan versi PC. Sync dua arah berikutnya melihat kedua sisi identik, dan konflik pun selesai.*

- **`--push --replace`** mengirim file dari Mac dan **menimpa** file yang berbeda di PC.
- Mau memakai **versi PC**? Pakai `--replace` tanpa `--push`: file PC menimpa file Mac yang berbeda.

> 🆕 **Rilis 0.8.5: `--keep-local` dan `--keep-remote`.** Pilih versi untuk file yang konflik saja, tanpa menyentuh file lain:
>
> ```bash
> jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-local Laporan/laporan-akhir.docx   # versi Mac
> jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-remote Laporan                     # versi PC, untuk satu folder
> jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-local .                            # versi Mac, untuk semua konflik
> ```
>
> `--keep-local` dan `--keep-remote` hanya berlaku untuk file yang konflik. File lain tetap mengikuti aturan biasa. Dengan versi ini, peringatan di bawah tidak berlaku lagi.

![Sync --two-way melaporkan CONFLICT catatan-rapat.md dan berakhir dengan kode keluar 7. Lalu sync dengan --keep-local catatan-rapat.md mengirim versi Mac: SEND catatan-rapat.md (conflict: keeping this computer's version)](images/2026-12-25-sync-dua-arah-mac-dan-windows/11-keep-local.png)

*Di 0.8.5: konflik berakhir dengan kode 7, lalu `--keep-local` memilih versi Mac untuk file itu saja.*

PATH boleh ditulis relatif terhadap folder sync (`catatan-rapat.md`), atau seperti hasil Tab dari folder tempat kamu berada (`Proyek/catatan-rapat.md`, `~/Proyek/catatan-rapat.md`).

### 10.3 🆕 Dari aplikasi desktop (0.8.5)

Tidak suka Terminal? Aplikasi desktop 0.8.5 punya halaman **Sync a folder**. Isi alamat share, simpan key-nya sekali, pilih folder dan **Two-way**, lalu klik **Preview** atau **Sync now**. File yang konflik muncul dengan tombol **Keep mine** (versi Mac) dan **Keep theirs** (versi PC). Centang **Sync every hour in the background** untuk menjadwalkannya, seperti `--schedule 1h`.

![Halaman Sync a folder di aplikasi desktop: alamat 100.64.0.10, folder /Users/nama/Proyek, mode Two-way dengan Sync deletions, lalu hasil "1 conflict to choose" untuk catatan-rapat.md dengan tombol Keep mine dan Keep theirs](images/2026-12-25-sync-dua-arah-mac-dan-windows/12-desktop-sync.png)

*Hasil sync yang konflik di aplikasi desktop. Satu klik memilih versi yang dipakai di kedua komputer.*

Di halaman **Share a folder** di PC, centang **Keep the same access key next time** dan **Share this folder again when Jalantol starts**. Bersama **Launch Jalantol when I sign in**, share itu menyala lagi setelah PC restart dengan key yang sama. Ini versi aplikasi desktop dari `jalantol service install`.

> ⚠️ **Selalu `--dry-run` dulu untuk Cara B.** `--replace` menimpa **setiap** file yang berbeda, bukan hanya file yang konflik. Rencananya harus berisi file yang konflik saja (`1 planned` di contoh ini). Kalau rencananya berisi file lain, berarti ada perubahan yang belum tersinkron. Jalankan dulu sync dua arah, selesaikan konfliknya satu per satu, atau pakai Cara A.

---

## 11. Pengaman dari folder yang rusak: `--max-change`

Sync dua arah punya satu risiko besar: kalau satu sisi **rusak**, misalnya terkena ransomware yang mengenkripsi semua file, kerusakan itu terlihat seperti "edit" biasa. Sync yang patuh akan menyebarkannya ke mesin yang sehat.

Karena itu, tambahkan **`--max-change`**. Contoh ini mensimulasikan PC yang semua filenya tiba-tiba berubah:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30
```

![sync --two-way --max-change 30 merencanakan GET untuk ketujuh file, lalu berhenti: stopped before writing anything: this run would overwrite 7 of the 7 files in this folder (100%), more than --max-change 30%. echo $? menampilkan 5](images/2026-12-25-sync-dua-arah-mac-dan-windows/08-max-change.png)

*Ketujuh file di PC berubah sekaligus. Jalantol berhenti **sebelum menulis apa pun**, dan salinan di Mac tetap utuh.*

> 🆕 Di 0.8.4, baris `GET` di atas tercetak sebelum pesan berhenti, seolah-olah file itu sudah diambil. Padahal belum. Rilis 0.8.5 hanya mencetak pesannya. Untuk melihat daftar filenya, jalankan perintah yang sama dengan `--dry-run`.

`--max-change 30` artinya: kalau sync ini akan **menimpa lebih dari 30% file** di salah satu sisi, berhenti dulu. Kode keluarnya `5`, jadi skrip atau jadwal bisa membedakannya dari error lain.

Kalau ini terjadi:

1. **Jangan jalankan ulang tanpa `--max-change`** sebelum kamu tahu penyebabnya.
2. Buka beberapa file yang berubah di sisi itu. Isinya acak, atau ada catatan tebusan? Itu ransomware. Ikuti [Selamat dari Ransomware](2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md).
3. Perubahannya memang disengaja (misalnya kamu mengekspor ulang semua file desain)? Jalankan sekali tanpa `--max-change`.

Angka 30 cocok untuk folder proyek sehari-hari. Kalau kamu sering mengubah hampir semua file sekaligus, naikkan angkanya, tapi jangan dibuang.

---

## 12. Sync otomatis

Daripada mengetik sync setiap kali, biarkan berjalan sendiri. Ada dua cara.

**Selama Terminal terbuka**, dengan `--every` (dalam detik):

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --every 300
```

![sync --two-way --max-change 30 --every 300: Sync: 0 send, 0 receive, 0 conflicts, lalu Next sync at 10:24:52](images/2026-12-25-sync-dua-arah-mac-dan-windows/09-every.png)

*Sync setiap 5 menit. Setiap putaran diakhiri dengan jam sync berikutnya. Tekan Control+C untuk berhenti.*

Kalau sebuah putaran gagal, misalnya karena PC sedang tidur atau ada konflik, Jalantol mencoba lagi setelah 30 detik, lalu dengan jeda yang makin panjang, sampai paling lama 15 menit atau selama interval kalau interval lebih panjang. Key yang ditolak menghentikannya.

**Tanpa Terminal**, dengan `--schedule` (0.8.4). Jalantol membuat agent launchd di Mac yang menjalankan sync ini setiap jam selama kamu login, tersembunyi dan tercatat di log:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --schedule 1h
jalantol sync 100.64.0.10 ~/Proyek --schedule-status
```

`--schedule-status` menampilkan jadwal berikutnya dan **hasil terakhir beserta penyebabnya**. Konflik yang belum kamu selesaikan muncul di sini sebagai sync yang gagal. Biasakan mengeceknya sesekali. `--unschedule` menghapus jadwalnya. Key harus sudah disimpan dengan `key save` ([bagian 4](#4-langkah-2-simpan-key-di-mac)), dan pakai alamat `100.x`, bukan nama PC (lihat [panduan Mac, bagian 14](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md#14-sync-otomatis-dengan-keychain-dan-launchd-mulai-084)).

---

## 13. Aturan main supaya tidak ada drama

| Aturan | Kenapa |
| --- | --- |
| **Jalankan sync dua arah dari satu client saja** (di sini: Mac). | Riwayat versi yang disepakati disimpan di client yang menjalankan sync. Dari mesin lain, riwayat itu tidak ada, jadi Jalantol mulai membandingkan dari awal dan setiap file yang berbeda menjadi konflik. |
| **Pakai alamat, port, dan folder share yang sama setiap kali.** | Riwayat dicatat per pasangan. Mengganti salah satunya berarti mulai membandingkan dari awal. |
| **Jangan hapus file `.jalantol-*` di folder Mac** (0.8.4). | Itu riwayatnya. Tanpa riwayat, setiap perbedaan menjadi konflik. 🆕 Sesudah 0.8.4 riwayatnya ada di folder data Jalantol. |
| **Hapus, ganti nama, dan pindahkan file di kedua mesin**, atau 🆕 pakai `--delete`. | Tanpa `--delete`, penghapusan tidak pernah disebarkan ([bagian 8](#8-file-yang-dihapus-kembali-lagi)). |
| **`--dry-run` dulu saat ragu.** | Rencana tidak mengubah apa pun, termasuk riwayat. |
| **Selalu pakai `--max-change`** untuk sync otomatis. | Satu sisi yang rusak tidak boleh merusak sisi lain ([bagian 11](#11-pengaman-dari-folder-yang-rusak---max-change)). |
| **Tetap punya backup.** | Sync menyamakan dua folder, termasuk kesalahan yang kamu buat dengan sengaja. Backup berversi seperti [backup Google Drive](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) bisa mengembalikan versi kemarin. |

Beberapa hal yang sengaja **tidak** disinkronkan: nama yang diawali titik (`.git`, `.DS_Store`), symlink, file khusus, dan folder kosong. Atribut dan izin file juga tidak ikut, hanya isinya.

---

## 14. Troubleshooting

| Pesan | Artinya | Solusi |
| --- | --- | --- |
| `CONFLICT  ...  (both versions kept)` lalu `Error: resolve conflicts by making both versions identical, then sync again` (🆕 mulai 0.8.5: `Error: 1 conflict to resolve: ...`) | Kedua mesin mengubah file yang sama secara berbeda. | Ikuti [bagian 10](#10-menyelesaikan-konflik). Setiap sync melaporkan konflik yang sama sampai kedua versi identik. |
| Banyak `CONFLICT` sekaligus, padahal kamu tidak mengedit apa-apa | Riwayat sync hilang atau tidak dipakai: alamat, port, atau folder share berbeda dari biasanya, atau file `.jalantol-*` terhapus. | Pakai lagi alamat dan port yang biasa. Kalau riwayatnya memang hilang, pilih satu versi untuk seluruh folder dengan Cara B ([bagian 10.2](#102-cara-b-pilih-salah-satu-versi)), setelah `--dry-run`, atau 🆕 dengan `--keep-local .` mulai 0.8.5. |
| File yang sudah dihapus muncul lagi | Dihapus di satu mesin saja. | Hapus juga di mesin lain ([bagian 8](#8-file-yang-dihapus-kembali-lagi)). |
| `Error: read-only share. Restart with --write to upload` | Share di PC dimulai tanpa `--write`. | Hentikan share (Ctrl+C) dan jalankan lagi dengan `--write`. Setelah itu simpan key barunya di Mac. |
| `Error: 401 Unauthorized: Invalid access key` | Share di PC sudah dimulai ulang, jadi key-nya berganti. | `jalantol key save 100.64.0.10` dengan key yang baru. |
| `Error: stopped before writing anything: this run would overwrite ...` | `--max-change` menahan sync karena terlalu banyak file berubah sekaligus. | Periksa dulu filenya ([bagian 11](#11-pengaman-dari-folder-yang-rusak---max-change)). |
| `the argument '--two-way' cannot be used with '--push'` (atau `--replace`) | `--two-way` tidak bisa digabung dengan `--push` atau `--replace`. | Pakai salah satu. `--push --replace` hanya untuk Cara B, sebagai sync satu arah. |
| `Error: another Jalantol sync is already running for ...` | Masih ada sync lain untuk folder yang sama, misalnya yang `--every` di jendela lain atau yang terjadwal. | Tunggu selesai, atau hentikan sync yang lain. Satu folder hanya bisa dipakai satu sync dalam satu waktu. |
| `Error: could not reach 100.64.0.10:7433...` | Mac tidak bisa menjangkau PC. | Cek Tailscale di kedua mesin (`tailscale ping 100.64.0.10`), dan bahwa PC menyala dan `serve` masih berjalan. |

---

## 15. Contekan perintah

**Di PowerShell PC Windows (host):**

```powershell
tailscale ip -4                                 # alamat Tailscale PC
jalantol serve D:\Proyek --tailscale --write    # share yang bisa ditulis
```

**Di Terminal Mac (client):**

```bash
jalantol key save 100.64.0.10                                         # simpan key share sekali
jalantol sync 100.64.0.10 ~/Proyek --two-way --dry-run                # rencana saja
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30          # sync dua arah
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --every 300   # tiap 5 menit
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --schedule 1h # tiap jam, tanpa Terminal
jalantol sync 100.64.0.10 ~/Proyek --schedule-status                  # hasil sync terjadwal terakhir

# Konflik, Cara B: pilih versi Mac (atau tanpa --push untuk versi PC)
jalantol sync 100.64.0.10 ~/Proyek --push --replace --dry-run
jalantol sync 100.64.0.10 ~/Proyek --push --replace

# 🆕 Rilis 0.8.5
jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-local PATH       # versi Mac untuk konflik di PATH (. untuk semua)
jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-remote PATH      # versi PC
jalantol sync 100.64.0.10 ~/Proyek --two-way --delete --max-change 30   # penghapusan ikut, ke .jalantol-trash
```

**🆕 Di PowerShell PC, mulai 0.8.5:**

```powershell
jalantol service install D:\Proyek --write     # share dengan key tetap, menyala saat login
jalantol service status                         # sedang jalan? folder dan sidik jari key
```

---

Sekarang folder proyekmu bisa ikut ke mana pun MacBook pergi, tanpa takut ada pekerjaan yang hilang diam-diam. Ingat tiga hal: **`--dry-run` saat ragu, hapus di kedua mesin, dan konflik itu kamu yang memutuskan.** Kalau artikel ini membantu, bagikan ke teman satu tim. Kalau ada langkah yang membingungkan, kabari kami supaya bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.4; bagian 🆕 untuk rilis sesudahnya. Semua screenshot berisi output asli dari build rilis macOS 0.8.4 (`Jalantol-0.8.4-macos-arm64.tar.gz`), dijalankan di Mac Apple silicon dalam folder rumah sementara. Supaya alamat Tailscale dan key sungguhan tidak tersebar, "PC Windows" untuk screenshot adalah share dari build yang sama di Mac itu, di `127.0.0.1` dengan access key contoh, dan edit "di PC" dilakukan langsung pada folder share-nya. Di screenshot, alamat `127.0.0.1:7533` ditampilkan sebagai alamat contoh `100.64.0.10`, dan folder rumah sebagai `/Users/nama`. Key diberikan lewat `JALANTOL_TOKEN`, bukan `key save`, jadi tidak ada yang tersimpan di Keychain; output sync-nya sama. Isi file adalah data acak dengan ukuran yang wajar, dan "serangan" di bagian 11 hanyalah skrip yang menimpa file demo. Karena share berjalan di komputer yang sama, kecepatan transfer di screenshot jauh lebih tinggi daripada lewat Tailscale. Output `serve` di bagian 3 mengikuti format yang dicetak program yang sama di Windows. Screenshot 🆕 (trash, `--keep-local`, dan aplikasi desktop) berasal dari build 0.8.5 dari repository ini, dengan share yang dijalankan ulang memakai build yang sama. Halaman desktopnya adalah halaman aplikasi itu sendiri dengan keadaan aplikasi simulasi yang menampilkan konflik yang sama. Screenshot dibuat dengan `scripts/docs/two-way-sync-shots.cjs`.*
