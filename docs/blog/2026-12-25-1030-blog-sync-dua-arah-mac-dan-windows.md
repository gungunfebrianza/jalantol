---
title: "Sync Dua Arah Mac dan Windows Tanpa Drama: Konflik, File yang Dihapus, dan --dry-run"
date: 2026-12-25 10:30
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (fitur terbaru pasca-0.8.5 ditandai 🆕)
tags: [tutorial, macos, windows, sync, two-way, tailscale, konflik]
---

# Sync Dua Arah Mac dan Windows Tanpa Drama: Konflik, File yang Dihapus, dan `--dry-run`

Halo lagi, teman-teman komunitas! 👋

Ini skenario yang mungkin kamu alami setiap minggu:

> Di kantor, saya mengerjakan laporan dan anggaran di **PC Windows**. Di kereta dan di rumah, saya melanjutkannya di **MacBook**. Saya ingin satu folder proyek yang **sama di kedua mesin**, tanpa flashdisk dan tanpa mengunggah semuanya ke cloud dulu.

Di [panduan sync DGX Spark](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md) kita memakai `sync` satu arah: satu mesin membagikan, mesin lain mengambil. Kali ini kedua mesin sama-sama mengedit, jadi kita pakai **`--two-way`**. Mode ini paling berguna, tapi juga yang paling sering disalahpahami. Tiga pertanyaan yang selalu muncul:

- *Kalau saya menghapus file di Mac, apakah ikut terhapus di PC?* (Tidak, kecuali kamu minta dengan `--delete`. Ada alasannya.)
- *Kalau saya dan PC mengedit file yang sama, versi siapa yang menang?* (Tidak ada. Kamu yang memutuskan.)
- *Bagaimana saya tahu apa yang akan terjadi sebelum terjadi?* (`--dry-run`.)

Artikel ini menjawab ketiganya dengan contoh nyata, termasuk cara menyelesaikan konflik, trash untuk file yang dihapus, dan pengaman supaya folder yang rusak tidak ikut tersebar.

Semua output di artikel ini **asli**, hasil menjalankan build rilis 0.8.5. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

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
4. **Penghapusan hanya ikut kalau kamu minta (`--delete`)**, dan file yang dihapus masuk trash, tidak hilang. Penjelasannya di [bagian 8](#8-file-yang-dihapus-kembali-lagi).
5. **Kalau kedua sisi mengedit file yang sama secara berbeda, itu konflik.** Jalantol membiarkan **kedua versi apa adanya**, file lain tetap disinkronkan, lalu kamu yang memutuskan.

---

## 2. Yang perlu disiapkan

- **PC Windows dengan Jalantol 0.8.5.** Kalau belum, ikuti [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md). Contoh di sini menganggap `jalantol` sudah ada di PATH. Kalau belum, pakai `.\jalantol.exe` dari foldernya.
- **MacBook dengan Jalantol 0.8.5.** Ikuti [panduan install Mac](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md) sampai `jalantol --version` jalan dari folder mana pun.
- **Tailscale aktif di kedua mesin**, dengan akun yang sama. Di artikel ini alamat Tailscale PC adalah `100.64.0.10`. Ganti dengan alamat PC kamu (`tailscale ip -4` di PC), atau pakai nama perangkatnya.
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

**Supaya share tetap menyala dengan key yang sama**, jalankan sebagai service. Jalantol memasang task di Task Scheduler yang menyalakan share setiap kamu masuk ke Windows, dan menyalakannya lagi dalam 5 menit kalau berhenti:

```powershell
jalantol service install D:\Proyek --write
jalantol service status
```

Key-nya dicetak sekali. Simpan di Mac dengan `key save` (langkah berikutnya), dan kamu tidak perlu menyimpannya lagi setelah PC restart. `jalantol service uninstall` menghapus share itu. PC tetap bangun selama tersambung ke listrik. Laptop yang memakai baterai hanya tetap bangun selama share dipakai, ditambah 5 menit.

Lebih suka tanpa terminal? Aplikasi desktop bisa membagikan folder dengan dua klik. Lihat [Bagikan Folder dalam Dua Klik](2026-12-25-0230-blog-bagikan-folder-dua-klik-aplikasi-desktop.md), centang **Allow uploads and replacements** supaya share-nya bisa ditulis, dan centang **Keep the same access key next time** supaya key-nya tetap.

> ⚠️ **Bagikan folder proyek saja**, bukan seluruh `D:\` atau folder Documents. Sync dua arah menyamakan **seluruh** isi share, termasuk subfolder.

---

## 4. Langkah 2: Simpan key di Mac

Di Terminal Mac, simpan key share itu sekali ke **macOS Keychain**:

```bash
jalantol key save 100.64.0.10
```

Jalantol menanyakan key (tidak tampil saat diketik), mencobanya ke share, lalu menyimpannya. Sejak itu `ls`, `get`, `send`, dan `sync` ke `100.64.0.10` memakainya otomatis, termasuk sync terjadwal di [bagian 12](#12-sync-otomatis).

Kalau share di PC dijalankan ulang tanpa service, key-nya berganti dan sync akan menolak dengan `Invalid access key`. Jalankan `jalantol key save 100.64.0.10` lagi dengan key yang baru.

> ℹ️ **Alamat `100.x` atau nama PC?** Sama saja. Riwayat sync dua arah dicatat per **share**, yaitu komputer dan foldernya, bukan per alamat yang kamu ketik. `kantor-pc` hari ini dan `100.64.0.10` besok tetap satu riwayat. Hanya mengganti folder yang dibagikan, atau memindahkan folder di Mac, yang membuat Jalantol mulai membandingkan dari awal.

---

## 5. Langkah 3: Lihat rencananya dulu dengan `--dry-run`

Di PC ada laporan, anggaran, dan file desain. Di Mac sudah ada satu catatan, `ide-baru.md`, yang belum pernah ada di PC. Sebelum menyentuh apa pun, minta rencananya:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --dry-run
```

![Output sync --two-way --dry-run: enam baris GET untuk file dari PC, satu baris SEND ide-baru.md, dan ringkasan Plan: 1 to send, 6 to receive, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/01-dry-run.png)

*Rencana saja: belum ada satu file pun yang ditulis.*

Cara membacanya:

| Baris | Artinya |
| --- | --- |
| `GET  ...` | File akan **diambil dari PC** ke Mac. |
| `SEND  ...` | File akan **dikirim dari Mac** ke PC. |
| `DELETE  ...` | File akan dipindahkan ke trash, hanya dengan `--delete`. Lihat [bagian 8.1](#81-kalau-penghapusan-memang-harus-ikut---delete). |
| `CONFLICT  ...` | Kedua sisi berbeda dan Jalantol tidak akan memilih. Lihat [bagian 9](#9-saat-kedua-mesin-mengedit-file-yang-sama-konflik). |
| `Plan: 1 to send, 6 to receive, 0 conflicts` | Ringkasannya. |

`--dry-run` tidak mengubah file dan tidak mengubah riwayat sync. Biasakan menjalankannya setiap kali kamu ragu, terutama **sebelum sync dua arah pertama** dan setelah lama tidak sync.

---

## 6. Langkah 4: Sync dua arah yang pertama

Rencananya masuk akal? Jalankan tanpa `--dry-run`:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way
```

![Sync pertama: enam file GET, satu SEND, Transferred 3.1 MB, Sync: 1 sent, 6 received, 0 conflicts. Sync kedua: 0 sent, 0 received, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/02-sync-pertama.png)

*Sync pertama menyamakan kedua folder. Sync kedua tidak menemukan apa-apa untuk dikerjakan.*

Sekarang kedua mesin punya tujuh file yang sama, dan Jalantol sudah mencatat versi yang disepakati. Setiap file diperiksa dengan SHA-256 dan ditulis dulu di sebelah tujuannya, baru dipindahkan ke tempatnya. File yang gagal di tengah jalan tidak pernah menggantikan file yang bagus.

Riwayat itu disimpan di folder data Jalantol (`~/Library/Application Support/jalantol/sync`), **bukan** di `~/Proyek`. Folder proyekmu tetap bersih, dan iCloud Drive atau backup yang menyalin `~/Proyek` tidak ikut menyalin riwayatnya. Jalantol juga tidak pernah menyinkronkan nama yang diawali titik, jadi `.DS_Store` buatan Finder tidak ikut ke PC.

---

## 7. Edit di dua mesin, satu perintah

Sehari kemudian:

- di **PC**, anggaran diperbarui di Excel (`Laporan/anggaran-2027.xlsx`),
- di **Mac**, satu baris ditambahkan ke `catatan-rapat.md`.

Satu perintah membereskan keduanya:

![echo menambah satu baris ke catatan-rapat.md, lalu sync: GET Laporan/anggaran-2027.xlsx, SEND catatan-rapat.md, Sync: 1 sent, 1 received, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/03-edit-dua-sisi.png)

*Anggaran baru turun ke Mac, catatan rapat naik ke PC.*

Ini aturan nomor 2 dari [bagian 1](#1-gambaran-besarnya): Jalantol tahu anggaran di Mac **tidak berubah** sejak sync terakhir, jadi versi PC boleh menggantikannya. Begitu juga catatan rapat di PC.

> 💡 **Tutup file sebelum sync.** File yang sedang ditulis program lain (misalnya dokumen yang masih terbuka dan baru disimpan setengah) dilaporkan sebagai tidak terbaca dan dilewati. Tidak berbahaya, tapi file itu baru tersinkron di sync berikutnya.

---

## 8. File yang dihapus kembali lagi

Logo lama sudah tidak dipakai, jadi kamu menghapusnya di Mac. Lalu sync:

![rm ~/Proyek/Desain/logo-lama.png, lalu sync: GET Desain/logo-lama.png (deleted here; deletions are not synced without --delete). ls menunjukkan logo-lama.png ada lagi](images/2026-12-25-sync-dua-arah-mac-dan-windows/04-hapus-kembali.png)

*`logo-lama.png` kembali lagi, dan Jalantol menulis alasannya: penghapusan tidak disinkronkan tanpa `--delete`.*

Ini bukan bug. **Tanpa `--delete`, Jalantol tidak pernah menyebarkan penghapusan.** Alasannya sederhana: penghapusan yang ikut tersebar adalah cara tercepat kehilangan data. Salah hapus di satu mesin, laptop dicuri, atau ransomware yang menghapus file asli setelah mengenkripsinya, semuanya akan ikut menghapus salinan yang sehat di mesin lain.

Tanpa `--delete`, **hapus file di kedua mesin** supaya tidak kembali: hapus di Mac, hapus file yang sama di PC (File Explorer, atau `Remove-Item` di PowerShell), lalu sync. Hal yang sama berlaku untuk **mengganti nama** dan **memindahkan** file: nama baru dikirim ke PC, tetapi nama lama juga kembali dari PC.

### 8.1 Kalau penghapusan memang harus ikut: `--delete`

Kalau kamu ingin penghapusan ikut tersinkron, tambahkan **`--delete`**. Contohnya, kali ini logo lama dihapus di PC:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --delete
jalantol trash list ~/Proyek
```

![sync --two-way --delete: DELETE Desain/logo-lama.png (deleted on the share; moved to the trash here), Sync: 0 sent, 0 received, 1 deleted, 0 conflicts. jalantol trash list menampilkan file itu dengan ukurannya](images/2026-12-25-sync-dua-arah-mac-dan-windows/08-delete-trash.png)

*Dihapus di PC, dipindahkan ke trash di Mac. Tidak ada yang hilang permanen.*

File yang dihapus di satu mesin, dan **tidak diubah** di mesin lain sejak sync terakhir, tidak dihapus permanen di mesin lain. File itu **dipindahkan ke folder `.jalantol-trash/TANGGAL/`** di sana.

- Kalau mesin lain **mengedit** file itu, editnya menang: file itu kembali, tidak dihapus.
- Mengganti nama juga ikut tersinkron: nama baru dikirim, nama lama masuk trash.
- Penghapusan ikut dihitung oleh `--max-change` ([bagian 11](#11-pengaman-dari-folder-yang-rusak---max-change)), jadi ransomware yang menghapus file asli tetap tertahan.
- Jalantol di **PC juga harus 0.8.5 atau lebih baru**, karena PC-lah yang memindahkan filenya ke trash.

Folder trash diawali titik, jadi tidak pernah ikut tersinkron, dan Finder menyembunyikannya (tekan **⌘ Shift .** untuk menampilkannya). Lebih mudah lewat Terminal:

```bash
jalantol trash list ~/Proyek                                # isi trash, hari terbaru dulu
jalantol trash restore ~/Proyek Desain/logo-lama.png        # kembalikan satu file; sync berikutnya mengirimnya lagi
jalantol trash restore ~/Proyek --day 2026-12-25            # 🆕 kembalikan semua file di hari itu tanpa menimpa file yang ada
jalantol trash restore ~/Proyek --all                       # 🆕 kembalikan semua hari sekaligus (terbaru dulu)
jalantol trash empty ~/Proyek                               # kosongkan permanen
```

Isi trash yang sudah **30 hari** dihapus sendiri: di PC saat share berjalan, di Mac setelah sync dengan `--delete`. Perintah `jalantol trash` dijalankan di komputer yang menyimpan trash itu. Untuk trash di PC, jalankan di PowerShell PC, misalnya `jalantol trash list D:\Proyek`. 🆕 Di Aplikasi Desktop, tab **Sync a folder** kini juga punya panel **Trash (`.jalantol-trash`)** dengan tombol **Restore** per file maupun **Restore all from YYYY-MM-DD**.

---

## 9. Saat kedua mesin mengedit file yang sama: konflik

Pagi ini rekan di kantor menambahkan rencana tahap 2 ke `catatan-rapat.md` di PC. Di kereta, sebelum sync, kamu menambahkan rencana tahap 3 ke file yang sama di Mac. Sekarang ada **dua versi berbeda** dari satu file, dan keduanya berubah sejak sync terakhir:

![echo menambah baris tahap 3 di Mac, lalu sync: CONFLICT catatan-rapat.md (both versions kept), Sync: 0 sent, 0 received, 1 conflict, Error: 1 conflict to resolve. echo $? menampilkan 7](images/2026-12-25-sync-dua-arah-mac-dan-windows/05-konflik.png)

*Konflik: kedua versi dibiarkan apa adanya, dan sync berakhir dengan kode keluar 7.*

Yang terjadi:

- **Tidak ada yang ditimpa.** Versi PC tetap di PC, versi Mac tetap di Mac.
- **File lain tetap disinkronkan.** Kalau ada perubahan lain, perubahan itu tetap dikirim dan diambil. Hanya file yang konflik yang ditahan.
- **Sync berakhir dengan kode keluar `7`**, khusus untuk konflik, supaya sync terjadwal bisa membedakan "ada yang perlu dipilih" dari "PC sedang mati". Selama konflik belum selesai, setiap sync berikutnya melaporkan konflik yang sama.

Kenapa Jalantol tidak memakai versi yang paling baru saja? Karena "paling baru" belum tentu "paling benar". Di contoh ini, kedua versi berisi pekerjaan yang ingin kamu simpan. Kalau salah satunya dipilih otomatis, satu tahap rencana hilang tanpa pemberitahuan.

Konflik juga dilaporkan **sebelum apa pun disalin** untuk dua nama yang hanya berbeda huruf besar-kecil, misalnya `Foto.jpg` dan `foto.jpg`. Mac dan Windows sama-sama menganggap keduanya nama yang sama, jadi salah satunya harus diganti namanya dulu.

---

## 10. Menyelesaikan konflik

Pesan errornya sudah memberi tahu caranya: buat kedua versi sama, simpan keduanya dengan nama berbeda, atau pilih satu. Ada tiga cara yang praktis.

### 10.1 Cara A: simpan kedua versi, gabungkan dengan tenang

Cara paling aman saat kamu belum tahu isi versi PC. Ganti nama versi Mac, lalu sync:

```bash
mv ~/Proyek/catatan-rapat.md ~/Proyek/"catatan-rapat (Mac).md"
jalantol sync 100.64.0.10 ~/Proyek --two-way
```

![mv catatan-rapat.md menjadi catatan-rapat (Mac).md, lalu sync: SEND catatan-rapat (Mac).md, GET catatan-rapat.md, 0 conflicts. ls menunjukkan kedua file](images/2026-12-25-sync-dua-arah-mac-dan-windows/06-simpan-dua-versi.png)

*Versi Mac dikirim dengan nama baru, versi PC turun dengan nama aslinya. Konflik selesai, dan tidak ada yang hilang.*

Sekarang kedua mesin punya **kedua versi**. Buka keduanya, gabungkan isinya ke `catatan-rapat.md`, lalu:

1. Hapus `catatan-rapat (Mac).md` di **kedua** mesin (atau sekali di Mac, lalu sync dengan `--delete`).
2. Jalankan sync. Versi gabungan dikirim ke PC sebagai edit biasa.

Cara ini cocok untuk dokumen teks, catatan, dan file yang bisa digabungkan. Untuk file Office, Word dan Excel juga punya fitur *Compare* untuk membandingkan dua versi.

### 10.2 Cara B: pilih salah satu versi dengan `--keep-local` atau `--keep-remote`

Kalau kamu sudah tahu versi mana yang benar, pilih langsung. Contohnya, `Laporan/laporan-akhir.docx` diedit di kedua mesin, dan versi Mac (yang sudah kamu gabungkan) yang benar:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-local Laporan/laporan-akhir.docx
```

![Sync --two-way melaporkan CONFLICT Laporan/laporan-akhir.docx. Lalu sync dengan --keep-local Laporan/laporan-akhir.docx: SEND Laporan/laporan-akhir.docx (conflict: keeping this computer's version), Sync: 1 sent, 0 received, 0 conflicts](images/2026-12-25-sync-dua-arah-mac-dan-windows/07-pilih-satu-versi.png)

*`--keep-local` memakai versi Mac untuk file itu saja. File lain tetap mengikuti aturan biasa.*

- **`--keep-local PATH`** memakai versi komputer ini (Mac) dan mengirimnya ke PC.
- **`--keep-remote PATH`** memakai versi share (PC) dan mengambilnya ke Mac.
- PATH bisa satu file, satu folder (`--keep-remote Laporan` untuk semua konflik di folder itu), atau `.` untuk semua konflik.
- PATH boleh ditulis relatif terhadap folder sync (`Laporan/laporan-akhir.docx`), atau seperti hasil Tab dari folder tempat kamu berada (`Proyek/Laporan/laporan-akhir.docx`, `~/Proyek/Laporan/laporan-akhir.docx`).

Keduanya hanya berlaku untuk file yang **konflik**. Kalau PATH tidak sedang konflik, Jalantol menulis `No conflict at …` dan tidak mengubah apa pun di situ.

### 10.3 Cara C: dari aplikasi desktop

Tidak suka Terminal? Aplikasi desktop punya halaman **Sync a folder**. Isi alamat share, simpan key-nya sekali, pilih folder dan **Two-way**, lalu klik **Preview** atau **Sync now**. File yang konflik muncul dengan tombol **Keep mine** (versi Mac) dan **Keep theirs** (versi PC).

![Halaman Sync a folder di aplikasi desktop: alamat 100.64.0.10, folder /Users/nama/Proyek, mode Two-way dengan Sync deletions, lalu hasil "1 conflict to choose" untuk catatan-rapat.md dengan tombol Keep mine dan Keep theirs](images/2026-12-25-sync-dua-arah-mac-dan-windows/11-desktop-sync.png)

*Hasil sync yang konflik di aplikasi desktop. Satu klik memilih versi yang dipakai di kedua komputer.*

Selama sync berjalan, halaman itu menampilkan barisnya yang terakhir dan tombol **Stop the sync**. File yang sudah selesai tetap ada, dan sync berikutnya melanjutkan dari situ. 🆕 Di build terbaru, halaman **Sync a folder** juga sudah menyertakan:

- **Safety limit (`--max-change`)** aktif otomatis di `30%` (bisa diubah ke `10%`, `30%`, `50%`, `80%`, atau `Off`) dengan banner peringatan kuning khusus bila sync berhenti karena batas pengaman (kode keluar `5`).
- **Sync in the background** dengan pilihan interval `15m`, `30m`, `1h`, `6h`, atau `1d` beserta tombol **View log**.
- Panel **Trash (`.jalantol-trash`)** untuk melihat dan memulihkan file terhapus per file maupun per hari.

---

## 11. Pengaman dari folder yang rusak: `--max-change`

Sync dua arah punya satu risiko besar: kalau satu sisi **rusak**, misalnya terkena ransomware yang mengenkripsi semua file, kerusakan itu terlihat seperti "edit" biasa. Sync yang patuh akan menyebarkannya ke mesin yang sehat.

Karena itu, tambahkan **`--max-change`**. Contoh ini mensimulasikan PC yang semua filenya tiba-tiba berubah:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30
```

![sync --two-way --max-change 30 berhenti: stopped before writing anything: this run would overwrite or delete 6 of the 6 files in this folder (100%), more than --max-change 30%. echo $? menampilkan 5](images/2026-12-25-sync-dua-arah-mac-dan-windows/09-max-change.png)

*Semua file di PC berubah sekaligus. Jalantol berhenti **sebelum menulis apa pun**, dan salinan di Mac tetap utuh.*

`--max-change 30` artinya: kalau sync ini akan **menimpa atau menghapus lebih dari 30% file** di salah satu sisi, berhenti dulu. Kode keluarnya `5`, jadi skrip atau jadwal bisa membedakannya dari error lain.

Kalau ini terjadi:

1. **Jangan jalankan ulang tanpa `--max-change`** sebelum kamu tahu penyebabnya.
2. Jalankan perintah yang sama dengan `--dry-run` untuk melihat daftar filenya, lalu buka beberapa file yang berubah di sisi itu. Isinya acak, atau ada catatan tebusan? Itu ransomware. Ikuti [Selamat dari Ransomware](2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md).
3. Perubahannya memang disengaja (misalnya kamu mengekspor ulang semua file desain)? Jalankan sekali tanpa `--max-change`.

Angka 30 cocok untuk folder proyek sehari-hari. Kalau kamu sering mengubah hampir semua file sekaligus, naikkan angkanya, tapi jangan dibuang.

---

## 12. Sync otomatis

Daripada mengetik sync setiap kali, biarkan berjalan sendiri. Ada tiga cara.

**Selama Terminal terbuka**, dengan `--every` (bisa angka detik seperti `300`, atau 🆕 format durasi seperti `5m`, `30m`, `1h` — sama dengan `--schedule`):

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --every 5m
```

![sync --two-way --max-change 30 --every 300: Sync: 0 sent, 0 received, 0 conflicts, lalu Next sync at dengan jam putaran berikutnya](images/2026-12-25-sync-dua-arah-mac-dan-windows/10-every.png)

*Sync setiap 5 menit. Setiap putaran diakhiri dengan jam sync berikutnya. Tekan Control+C untuk berhenti.*

Kalau sebuah putaran gagal, misalnya karena PC sedang tidur atau ada konflik, Jalantol mencoba lagi setelah 30 detik, lalu dengan jeda yang makin panjang, sampai paling lama 15 menit atau selama interval kalau interval lebih panjang. Key yang ditolak menghentikannya.

**Tanpa Terminal**, dengan `--schedule`. Jalantol membuat agent launchd di Mac yang menjalankan sync ini setiap jam selama kamu login, tersembunyi dan tercatat di log:

```bash
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --schedule 1h
jalantol sync 100.64.0.10 ~/Proyek --schedule-status
```

`--schedule-status` menampilkan jadwal berikutnya dan **hasil terakhir beserta penyebabnya**. Konflik yang belum kamu selesaikan muncul di sini sebagai `conflicts to resolve`. Biasakan mengeceknya sesekali. `--unschedule` menghapus jadwalnya. Key harus sudah disimpan dengan `key save` ([bagian 4](#4-langkah-2-simpan-key-di-mac)).

**Dari aplikasi desktop**, dengan **Sync every hour in the background** di halaman **Sync a folder** ([bagian 10.3](#103-cara-c-dari-aplikasi-desktop)).

---

## 13. Aturan main supaya tidak ada drama

| Aturan | Kenapa |
| --- | --- |
| **Jalankan sync dua arah dari satu client saja** (di sini: Mac). | Riwayat versi yang disepakati disimpan di client yang menjalankan sync. Dari mesin lain, riwayat itu tidak ada, jadi Jalantol mulai membandingkan dari awal dan setiap file yang berbeda menjadi konflik. |
| **Jangan ganti folder share atau pindahkan folder di Mac** tanpa perlu. | Riwayat dicatat per share dan per folder lokal. Nama atau alamat PC boleh berganti. |
| **Hapus, ganti nama, dan pindahkan file di kedua mesin**, atau pakai `--delete`. | Tanpa `--delete`, penghapusan tidak pernah disebarkan ([bagian 8](#8-file-yang-dihapus-kembali-lagi)). |
| **`--dry-run` dulu saat ragu.** | Rencana tidak mengubah apa pun, termasuk riwayat. |
| **Selalu pakai `--max-change`** untuk sync otomatis. | Satu sisi yang rusak tidak boleh merusak sisi lain ([bagian 11](#11-pengaman-dari-folder-yang-rusak---max-change)). |
| **Tetap punya backup.** | Sync menyamakan dua folder, termasuk kesalahan yang kamu buat dengan sengaja. Backup berversi seperti [backup Google Drive](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) bisa mengembalikan versi kemarin. |

Beberapa hal yang sengaja **tidak** disinkronkan: nama yang diawali titik (`.git`, `.DS_Store`, `.jalantol-trash`), symlink, file khusus, dan folder kosong. Atribut dan izin file juga tidak ikut, hanya isinya. File baru mendapat izin yang biasa di komputer penerima, dan file yang diganti mempertahankan izinnya.

---

## 14. Troubleshooting

| Pesan | Artinya | Solusi |
| --- | --- | --- |
| `CONFLICT  ...  (both versions kept)` lalu `Error: 1 conflict to resolve: ...` | Kedua mesin mengubah file yang sama secara berbeda. | Ikuti [bagian 10](#10-menyelesaikan-konflik). Setiap sync melaporkan konflik yang sama sampai selesai. |
| Banyak `CONFLICT` sekaligus, padahal kamu tidak mengedit apa-apa | Riwayat sync tidak dipakai: folder share berbeda dari biasanya, folder di Mac dipindah, atau sync dijalankan dari komputer lain. | Kembali ke folder yang biasa. Kalau riwayatnya memang baru, pilih satu versi untuk semuanya dengan `--keep-local .` atau `--keep-remote .` ([bagian 10.2](#102-cara-b-pilih-salah-satu-versi-dengan---keep-local-atau---keep-remote)), setelah `--dry-run`. |
| File yang sudah dihapus muncul lagi, dengan `(deleted here; deletions are not synced without --delete)` | Dihapus di satu mesin saja, tanpa `--delete`. | Hapus juga di mesin lain, atau sync dengan `--delete` ([bagian 8](#8-file-yang-dihapus-kembali-lagi)). |
| `the host is older than this version: upgrade Jalantol there to sync deletions with --delete` | Jalantol di PC lebih lama dari 0.8.5. | Update Jalantol di PC. |
| `No conflict at ...` | PATH di `--keep-local` atau `--keep-remote` tidak sedang konflik. | Cek nama file di baris `CONFLICT`, lalu ulangi dengan path itu. |
| `Error: read-only share. Restart with --write to upload` | Share di PC dimulai tanpa `--write`. | Hentikan share (Ctrl+C) dan jalankan lagi dengan `--write`. Setelah itu simpan key barunya di Mac. |
| `Error: 401 Unauthorized: Invalid access key` | Share di PC sudah dimulai ulang, jadi key-nya berganti. | `jalantol key save 100.64.0.10` dengan key yang baru, atau jalankan share sebagai service ([bagian 3](#3-langkah-1-bagikan-folder-proyek-dari-pc-windows)). |
| `Error: stopped before writing anything: this run would overwrite or delete ...` | `--max-change` menahan sync karena terlalu banyak file berubah sekaligus. | Periksa dulu filenya ([bagian 11](#11-pengaman-dari-folder-yang-rusak---max-change)). |
| `the argument '--two-way' cannot be used with '--push'` (atau `--replace`) | `--two-way` tidak bisa digabung dengan `--push` atau `--replace`. | Pakai `--keep-local` atau `--keep-remote` untuk memilih versi. |
| `Error: another Jalantol sync is already running for ...` | Masih ada sync lain untuk folder yang sama, misalnya yang `--every` di jendela lain atau yang terjadwal. | Tunggu selesai, atau hentikan sync yang lain. Satu folder hanya bisa dipakai satu sync dalam satu waktu. |
| `Error: could not reach 100.64.0.10:7433...` | Mac tidak bisa menjangkau PC. | Cek Tailscale di kedua mesin (`tailscale ping 100.64.0.10`), dan bahwa PC menyala dan share masih berjalan. |

---

## 15. Contekan perintah

**Di PowerShell PC Windows (host):**

```powershell
tailscale ip -4                                   # alamat Tailscale PC
jalantol serve D:\Proyek --tailscale --write      # share yang bisa ditulis
jalantol service install D:\Proyek --write        # share dengan key tetap, menyala saat login
jalantol service status                           # sedang jalan? folder dan sidik jari key
jalantol trash list D:\Proyek                     # yang dipindahkan --delete ke trash PC
```

**Di Terminal Mac (client):**

```bash
jalantol key save 100.64.0.10                                              # simpan key share sekali
jalantol sync 100.64.0.10 ~/Proyek --two-way --dry-run                     # rencana saja
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30               # sync dua arah
jalantol sync 100.64.0.10 ~/Proyek --two-way --delete --max-change 30      # penghapusan ikut, ke trash
jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-local PATH             # konflik: versi Mac (. untuk semua)
jalantol sync 100.64.0.10 ~/Proyek --two-way --keep-remote PATH            # konflik: versi PC
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --every 300   # tiap 5 menit
jalantol sync 100.64.0.10 ~/Proyek --two-way --max-change 30 --schedule 1h # tiap jam, tanpa Terminal
jalantol sync 100.64.0.10 ~/Proyek --schedule-status                       # hasil sync terjadwal terakhir
jalantol trash list ~/Proyek                                               # isi trash di Mac
jalantol trash restore ~/Proyek PATH                                       # kembalikan satu file dari trash
jalantol trash restore ~/Proyek --day 2026-12-25                           # 🆕 kembalikan semua file di hari itu
```

---

Sekarang folder proyekmu bisa ikut ke mana pun MacBook pergi, tanpa takut ada pekerjaan yang hilang diam-diam. Ingat tiga hal: **`--dry-run` saat ragu, `--delete` hanya kalau memang perlu, dan konflik itu kamu yang memutuskan.** Kalau artikel ini membantu, bagikan ke teman satu tim. Kalau ada langkah yang membingungkan, kabari kami supaya bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Diperbarui untuk Jalantol 0.8.6 (fitur terbaru pasca-0.8.5 ditandai 🆕; screenshot awal diambil dengan arsip rilis macOS 0.8.5).* Semua screenshot terminal berisi output asli dari build rilis macOS 0.8.5 (`Jalantol-0.8.5-macos-universal.tar.gz`), dijalankan di Mac Apple silicon dalam folder rumah sementara. Supaya alamat Tailscale dan key sungguhan tidak tersebar, "PC Windows" untuk screenshot adalah share dari build yang sama di Mac itu, di `127.0.0.1` dengan access key contoh, dan edit "di PC" dilakukan langsung pada folder share-nya. Di screenshot, alamat `127.0.0.1:7533` ditampilkan sebagai alamat contoh `100.64.0.10`, dan folder rumah sebagai `/Users/nama`. Key diberikan lewat `JALANTOL_TOKEN`, bukan `key save`, jadi tidak ada yang tersimpan di Keychain; output sync-nya sama. Isi file adalah data acak dengan ukuran yang wajar, dan "serangan" di bagian 11 hanyalah skrip yang menimpa file demo. Karena share berjalan di komputer yang sama, kecepatan transfer di screenshot jauh lebih tinggi daripada lewat Tailscale. Output `serve` di bagian 3 mengikuti format yang dicetak program yang sama di Windows. Halaman aplikasi desktop adalah halaman aplikasi itu sendiri dengan keadaan aplikasi simulasi yang menampilkan konflik yang sama. Screenshot dibuat dengan `scripts/docs/two-way-sync-shots.cjs`.*
