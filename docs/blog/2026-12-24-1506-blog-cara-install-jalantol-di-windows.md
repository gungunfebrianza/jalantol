---
title: "Panduan Lengkap Install Jalantol di Windows untuk Pemula"
date: 2026-12-24 15:06
author: Tim pengembang Jalantol
version: Jalantol 0.8.6
tags: [tutorial, windows, pemula, instalasi, google-drive, tailscale, sync, service]
---

# Panduan Lengkap Install Jalantol di Windows untuk Pemula

Halo teman-teman komunitas! 👋

Saya salah satu pengembang Jalantol. Di grup dan di kolom Issues, pertanyaan yang paling sering muncul selalu sama: *"Kak, cara install Jalantol di Windows gimana? Kok nggak ada installer-nya?"*

Wajar sekali ditanyakan. Jalantol memang berbeda dari aplikasi Windows kebanyakan. Tidak ada `setup.exe`, tidak ada tombol *Next, Next, Finish*. Jalantol adalah aplikasi **portable**: kamu cukup mengekstrak satu ZIP, lalu menjalankan program di dalamnya.

Di artikel ini saya ajak kamu pelan-pelan dari nol: mengunduh, memeriksa bahwa file unduhannya asli, menaruhnya di folder yang rapi, menjalankannya pertama kali, membagikan folder ke HP atau laptop lain, menyinkronkan folder (lewat terminal maupun aplikasi desktop), mem-backup ke Google Drive, sampai membuat share dan sync yang berjalan otomatis setiap kamu login ke Windows. Saya sengaja menulisnya panjang dan detail, karena saya ingin pemula yang baru pertama kali membuka PowerShell pun bisa mengikutinya tanpa bingung.

Ambil kopi dulu, kita mulai. ☕

---

## Daftar isi

1. [Sebenarnya Jalantol itu apa?](#1-sebenarnya-jalantol-itu-apa)
2. [Yang perlu disiapkan](#2-yang-perlu-disiapkan)
3. [Mengenal PowerShell (tenang, tidak seseram kelihatannya)](#3-mengenal-powershell-tenang-tidak-seseram-kelihatannya)
4. [Langkah 1: Unduh Jalantol dari GitHub](#4-langkah-1-unduh-jalantol-dari-github)
5. [Langkah 2: Pastikan file unduhan asli (cek SHA-256)](#5-langkah-2-pastikan-file-unduhan-asli-cek-sha-256)
6. [Langkah 3: Ekstrak ZIP dan pindahkan ke folder permanen](#6-langkah-3-ekstrak-zip-dan-pindahkan-ke-folder-permanen)
7. [Langkah 4: Menghadapi peringatan Windows SmartScreen](#7-langkah-4-menghadapi-peringatan-windows-smartscreen)
8. [Langkah 5: Tes pertama, cek versi dan daftar perintah](#8-langkah-5-tes-pertama-cek-versi-dan-daftar-perintah)
9. [Langkah 6 (opsional): Supaya `jalantol` bisa dipanggil dari mana saja](#9-langkah-6-opsional-supaya-jalantol-bisa-dipanggil-dari-mana-saja)
10. [Bagian A: Berbagi folder lewat browser](#10-bagian-a-berbagi-folder-lewat-browser)
11. [Bagian B: Akses dari HP atau laptop lain dengan Tailscale](#11-bagian-b-akses-dari-hp-atau-laptop-lain-dengan-tailscale)
12. [Bagian C: Backup ke Google Drive dengan aplikasi desktop](#12-bagian-c-backup-ke-google-drive-dengan-aplikasi-desktop)
13. [Bagian D: Backup Google Drive lewat terminal (alternatif)](#13-bagian-d-backup-google-drive-lewat-terminal-alternatif)
14. [Sync terjadwal dan share yang selalu menyala di Windows](#14-sync-terjadwal-dan-share-yang-selalu-menyala-di-windows)
15. [Update ke versi baru](#15-update-ke-versi-baru)
16. [Cara uninstall yang bersih](#16-cara-uninstall-yang-bersih)
17. [Troubleshooting: masalah yang sering ditanyakan](#17-troubleshooting-masalah-yang-sering-ditanyakan)
18. [Penutup](#18-penutup)

---

## 1. Sebenarnya Jalantol itu apa?

Sebelum install, kita samakan dulu pemahamannya, supaya kamu tahu apa yang sedang kamu pasang di komputermu.

Jalantol adalah **satu program kecil buatan Rust** yang bisa melakukan tiga hal utama:

| Fitur | Penjelasan sederhana | Perintah / Tab |
| --- | --- | --- |
| **Berbagi folder** | Folder di PC kamu bisa dibuka dari browser di HP atau laptop lain: lihat isi, unduh, bahkan unggah file. | `jalantol serve`, `service`, atau tab **Share a folder** |
| **Transfer dan sinkronisasi** | Salin file atau sinkronkan folder antar-komputer (satu arah atau dua arah), dengan verifikasi SHA-256, delta untuk file besar, dan resume kalau koneksi putus. | `jalantol get`, `send`, `sync`, atau tab **Sync a folder** |
| **Backup ke Google Drive** | Upload folder ke Google Drive kamu sendiri, dengan jadwal, penjaga ransomware, verifikasi, restore, dan enkripsi opsional. | `jalantol drive` atau tab **Drive backup** |

Nama "Jalantol" diambil dari jalan tol: jalur cepat dan privat yang menghubungkan perangkat-perangkatmu sendiri. Koneksi antar-perangkat biasanya lewat **Tailscale**, jaringan privat terenkripsi yang gratis untuk pemakaian pribadi. Folder kamu **tidak** dibuka ke internet publik.

Di dalam ZIP Windows ada **dua program**:

- **`jalantol.exe`**: program utama, dijalankan dari terminal (PowerShell). Semua fitur ada di sini.
- **`jalantol-desktop.exe`**: aplikasi berjendela dengan tiga tab — **Drive backup**, **Share a folder**, dan **Sync a folder**. Aplikasi ini menjalankan `jalantol.exe` di belakang layar, jadi **kedua file wajib berada di folder yang sama**.

> 💡 **Tidak suka terminal?** Setelah menyelesaikan Langkah 1 sampai 4, kamu bisa langsung membuka `jalantol-desktop.exe` dan memakai tab **Share a folder** ([Bagian 11.6](#116-tanpa-terminal-share-dari-aplikasi-desktop)), **Sync a folder** ([Bagian 11.7](#117-tanpa-terminal-sync-dari-aplikasi-desktop)), atau **Drive backup** ([Bagian C](#12-bagian-c-backup-ke-google-drive-dengan-aplikasi-desktop)). Tapi saya tetap sarankan membaca dasar-dasarnya, karena sangat membantu saat butuh mengecek sesuatu.

---

## 2. Yang perlu disiapkan

Daftarnya pendek:

- **Windows 10 atau Windows 11, 64-bit (x64).** Rilis Windows saat ini hanya untuk x64. Cek di **Settings → System → About → System type**; harus tertulis *64-bit operating system, x64-based processor*. Untuk sync terjadwal (`--schedule`) dan share otomatis (`service install`), dibutuhkan **Windows 10 versi 1809 atau lebih baru** (semua Windows 11 sudah memenuhi).
- **Sekitar 35 MB ruang disk** untuk programnya (ZIP-nya 11,2 MB).
- **Koneksi internet** untuk mengunduh.
- **Microsoft Edge WebView2 Runtime**, hanya untuk aplikasi desktop. Windows 11 sudah memilikinya. Di Windows 10 biasanya sudah terpasang lewat update Edge. Kalau belum, unduh *Evergreen Bootstrapper* dari [halaman resmi WebView2 Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
- **Untuk akses dari perangkat lain:** akun [Tailscale](https://tailscale.com/) (gratis), di PC dan di perangkat yang akan mengakses.
- **Untuk backup Google Drive:** akun Google dan sedikit kesabaran membuat *OAuth client* di Google Cloud. Langkahnya saya jelaskan detail di Bagian C.

Tidak perlu hak Administrator. Jalantol berjalan sebagai user biasa.

---

## 3. Mengenal PowerShell (tenang, tidak seseram kelihatannya)

Sebagian langkah di tutorial ini memakai **PowerShell**, terminal bawaan Windows. Kalau kamu belum pernah memakainya, ini bekal singkatnya.

**Cara membuka PowerShell:**

- Tekan tombol **Windows**, ketik `PowerShell`, lalu klik **Windows PowerShell**. Tidak perlu *Run as administrator*.
- **Cara favorit saya:** buka foldernya di File Explorer, klik area kosong pada kolom alamat di atas, ketik `powershell`, lalu tekan **Enter**. PowerShell langsung terbuka *di folder itu*.
- Di Windows 11 bisa juga klik kanan di area kosong folder → **Open in Terminal**.

**Lima hal yang perlu kamu tahu:**

1. Tulisan seperti `PS C:\Users\nama\Downloads>` disebut **prompt**. Artinya PowerShell siap menerima perintah, dan kamu sedang berada di folder `C:\Users\nama\Downloads`.
2. Ketik perintah, lalu tekan **Enter** untuk menjalankannya.
3. Untuk menjalankan program di folder yang sedang aktif, awali dengan `.\`, contohnya `.\jalantol.exe`. Ini aturan keamanan PowerShell, bukan kesalahan.
4. **Ctrl+C** menghentikan program yang sedang berjalan. Kamu akan sering memakainya untuk mematikan `jalantol serve`.
5. Path yang mengandung spasi harus diapit tanda kutip, misalnya `"D:\Foto Liburan"`.

Sepanjang artikel, setiap blok kode bertanda `powershell` adalah perintah yang kamu ketik (atau salin-tempel) ke PowerShell.

---

## 4. Langkah 1: Unduh Jalantol dari GitHub

Jalantol dirilis di GitHub. **Selalu unduh dari halaman rilis resmi**, jangan dari mirror atau grup chat. Alasannya saya bahas di langkah berikutnya.

1. Buka halaman rilis: **<https://github.com/gungunfebrianza/jalantol/releases/latest>**
2. Gulir ke bawah sampai bagian **Assets** di bawah catatan rilis.
3. Unduh dua file:
   - `Jalantol-0.8.6-windows-x64.zip`, programnya.
   - `Jalantol-0.8.6-windows-x64.zip.sha256`, "sidik jari" untuk memeriksa keaslian ZIP.

![Halaman rilis Jalantol v0.8.6 di GitHub beserta daftar perubahannya](images/2026-12-24-install-jalantol-di-windows/01-halaman-rilis-github.png)

*Halaman rilis v0.8.6 di GitHub. Gulir ke bawah sampai bagian **Assets** untuk mengunduh ZIP Windows beserta file `.sha256`-nya.*

Secara default kedua file masuk ke folder **Downloads** (`C:\Users\<nama-kamu>\Downloads`).

> 📝 **Catatan versi:** tutorial ini ditulis untuk **Jalantol 0.8.6**. Kalau saat kamu membaca sudah ada versi lebih baru, langkahnya tetap sama. Ganti saja angka `0.8.6` pada nama file.

> 🧑‍💻 **Untuk yang penasaran:** di README ada juga cara membangun dari source atau mengambil *build artifact* dari GitHub Actions. Untuk pemula, **pakai halaman Releases saja**. Rilis sudah diuji dan disertai checksum.

---

## 5. Langkah 2: Pastikan file unduhan asli (cek SHA-256)

Langkah ini sering dilewati, padahal penting. Bayangkan seseorang membagikan "Jalantol versi mod" yang sudah disisipi malware. Dari luar, ZIP-nya terlihat sama persis.

**SHA-256** adalah sidik jari digital sebuah file. Mengubah satu byte saja di dalam file akan menghasilkan sidik jari yang sama sekali berbeda. Kami menerbitkan sidik jari resminya dalam file `.sha256`, jadi kamu tinggal mencocokkan.

Buka PowerShell di folder **Downloads**, lalu jalankan:

```powershell
(Get-FileHash .\Jalantol-0.8.6-windows-x64.zip -Algorithm SHA256).Hash
Get-Content .\Jalantol-0.8.6-windows-x64.zip.sha256
```

![Hasil Get-FileHash yang cocok dengan isi file .sha256 untuk Jalantol 0.8.6](images/2026-12-24-install-jalantol-di-windows/03-cek-sha256.png)

*Perintah pertama menghitung sidik jari ZIP yang kamu unduh. Perintah kedua menampilkan sidik jari resmi. Keduanya harus sama.*

Bandingkan kedua deretan huruf dan angka itu. PowerShell menampilkan huruf kapital dan file `.sha256` huruf kecil (diikuti `*Jalantol-0.8.6-windows-x64.zip`, tanda bintang berarti mode biner). **Perbedaan kapitalisasi itu tidak masalah.** Yang penting urutan 64 karakternya identik. Untuk rilis 0.8.6, nilainya:

```text
8666413a3b902628553fd13b860be1df4bd7c3eb9e1caf98b1a6ccd8004c0b2c
```

Malas membandingkan dengan mata? Biarkan PowerShell yang mencocokkan:

```powershell
$hitung = (Get-FileHash .\Jalantol-0.8.6-windows-x64.zip -Algorithm SHA256).Hash
$resmi  = (Get-Content .\Jalantol-0.8.6-windows-x64.zip.sha256).Split(' ')[0]
if ($hitung -eq $resmi) { "COCOK - file asli" } else { "TIDAK COCOK - jangan dipakai!" }
```

Operator `-eq` di PowerShell tidak membedakan huruf besar dan kecil, jadi hasilnya langsung **COCOK** kalau filenya asli.

**Kalau hasilnya TIDAK COCOK:** jangan diekstrak. Hapus ZIP-nya, lalu unduh ulang dari halaman rilis resmi. Biasanya ini hanya karena unduhan terputus. Kalau tetap tidak cocok, kabari kami lewat Issues di GitHub.

---

## 6. Langkah 3: Ekstrak ZIP dan pindahkan ke folder permanen

### 6.1 Ekstrak

Ada dua cara. Pilih yang paling nyaman.

**Cara klik:** klik kanan ZIP → **Extract All...** → **Extract**.

**Cara PowerShell** (masih di folder Downloads):

```powershell
Expand-Archive .\Jalantol-0.8.6-windows-x64.zip -DestinationPath .
Get-ChildItem .\Jalantol-0.8.6-windows-x64
```

![Isi folder hasil ekstrak Jalantol 0.8.6: Guide, jalantol-desktop.exe, jalantol.exe, START-HERE.txt](images/2026-12-24-install-jalantol-di-windows/02-ekstrak-zip.png)

*Isi ZIP setelah diekstrak.*

Isinya:

| Isi | Fungsi |
| --- | --- |
| `jalantol.exe` | Program utama untuk terminal (±17,3 MB). |
| `jalantol-desktop.exe` | Aplikasi desktop untuk backup Google Drive, berbagi folder, dan sync folder (±11,8 MB). |
| `START-HERE.txt` | Petunjuk singkat dalam bahasa Inggris. Baca sekilas! |
| `Guide\` | Panduan lengkap Google Drive (`README.md`) beserta gambar-gambarnya. |

> ⚠️ **Jangan menjalankan program langsung dari dalam ZIP** (klik dua kali ZIP lalu klik dua kali `.exe` di dalamnya). Windows akan menjalankannya dari folder sementara. Aplikasi desktop tidak akan menemukan `jalantol.exe`, dan pengaturanmu bisa hilang. **Selalu ekstrak dulu.**

### 6.2 Pindahkan ke folder permanen

Folder Downloads bukan tempat yang baik untuk program yang akan dipakai lama, karena gampang terhapus waktu bersih-bersih. Bahkan kalau kamu memakai `service install` atau `sync --schedule` dari folder Downloads, Jalantol akan memberi peringatan supaya kamu memindahkannya dulu. Lokasi yang saya sarankan:

```text
C:\Users\<nama-kamu>\AppData\Local\Programs\Jalantol
```

Kenapa di situ?

- Itu lokasi standar Windows untuk program per-user. Banyak aplikasi seperti VS Code memakainya.
- Tidak butuh hak Administrator, berbeda dengan `C:\Program Files`.
- **Aplikasi Baper mencari Jalantol tepat di folder ini.** Kalau suatu saat kamu memakai Baper, tidak perlu memindahkan apa-apa lagi.

Perintah PowerShell-nya. `$env:LOCALAPPDATA` otomatis berisi `C:\Users\<nama-kamu>\AppData\Local`:

```powershell
$tujuan = "$env:LOCALAPPDATA\Programs\Jalantol"
New-Item -ItemType Directory -Force $tujuan | Out-Null
Copy-Item .\Jalantol-0.8.6-windows-x64\* $tujuan -Recurse -Force
Set-Location $tujuan
Get-ChildItem
```

Mulai sekarang semua contoh di artikel ini dijalankan dari folder tersebut. Prompt kamu akan terlihat seperti `PS C:\Users\nama\AppData\Local\Programs\Jalantol>`. Setelah disalin, file ZIP dan folder hasil ekstrak di Downloads boleh dihapus.

> 💡 **Tip:** folder `AppData` tersembunyi di File Explorer. Cara cepat membukanya: tekan **Win+R**, ketik `%LOCALAPPDATA%\Programs\Jalantol`, lalu **Enter**.

> ℹ️ Kamu juga boleh menaruhnya di tempat lain, misalnya `D:\Aplikasi\Jalantol`. Syaratnya cuma satu: **`jalantol.exe` dan `jalantol-desktop.exe` selalu berdampingan di folder yang sama.**

---

## 7. Langkah 4: Menghadapi peringatan Windows SmartScreen

Ini bagian yang paling sering bikin pemula panik, jadi saya jelaskan terus terang.

Build Windows Jalantol saat ini **belum ditandatangani secara digital** (*unsigned*). Hal ini tertulis juga di `START-HERE.txt`: *"This portable Windows build is unsigned."* Sertifikat code signing untuk Windows cukup mahal, dan untuk proyek komunitas seperti ini kami belum memilikinya.

Akibatnya, saat pertama kali menjalankan `jalantol-desktop.exe` dengan klik dua kali, Windows bisa menampilkan layar biru bertuliskan **"Windows protected your PC"**. Ini **bukan** tanda virus. Windows hanya bilang, *"Saya belum kenal penerbit program ini."*

Cara melanjutkan:

1. Klik tulisan kecil **More info**.
2. Pastikan nama aplikasinya `jalantol-desktop.exe`.
3. Klik **Run anyway**.

Peringatan ini hanya muncul sekali per file.

**Ada cara yang lebih rapi:** karena kamu sudah memverifikasi SHA-256 di Langkah 2, kamu bisa memberi tahu Windows bahwa file-file ini memang kamu percaya. Windows menandai file hasil unduhan internet dengan tanda khusus (*Mark of the Web*). Perintah ini menghapus tanda tersebut:

```powershell
Get-ChildItem "$env:LOCALAPPDATA\Programs\Jalantol" -Recurse | Unblock-File
```

Cara klik: klik kanan file `.exe` → **Properties** → centang **Unblock** di bagian bawah → **OK**.

> 🔒 **Aturan emas:** lakukan *Unblock* atau *Run anyway* **hanya** untuk file yang SHA-256-nya sudah kamu cocokkan dengan halaman rilis resmi. Jangan terapkan kebiasaan ini ke sembarang program dari internet.

> 🛡️ **Antivirus:** sesekali antivirus pihak ketiga bisa curiga pada program baru yang belum ditandatangani (*false positive*). Kalau itu terjadi, periksa ulang SHA-256-nya. Kalau cocok, tambahkan folder Jalantol ke pengecualian antivirus dan laporkan *false positive* tersebut ke vendor antivirusnya.

---

## 8. Langkah 5: Tes pertama, cek versi dan daftar perintah

Saatnya memastikan programnya bisa berjalan. Dari folder Jalantol:

```powershell
.\jalantol.exe --version
.\jalantol.exe --help
```

![Output jalantol 0.8.6 --version dan --help di PowerShell menampilkan semua perintah: drive, devices, key, schedules, trash, service, serve, ls, get, send, sync](images/2026-12-24-install-jalantol-di-windows/04-versi-dan-bantuan.png)

*Kalau muncul `jalantol 0.8.6` dan daftar perintah seperti ini, instalasi kamu berhasil. Selamat! 🎉*

Daftar perintah di `--help` adalah peta seluruh fitur Jalantol:

- `serve`: membagikan satu folder sampai Ctrl+C (Bagian A dan B).
- `devices`: melihat perangkat di jaringan Tailscale kamu.
- `ls`, `get`, `send`: melihat isi, mengunduh, dan mengunggah file ke share di komputer lain.
- `sync`: menyinkronkan seluruh folder, satu arah atau dua arah.
- `key` dan `schedules`: menyimpan access key share di **Windows Credential Manager** dan melihat semua sync terjadwal ([Bagian 14](#14-sync-terjadwal-dan-share-yang-selalu-menyala-di-windows)).
- `service`: menjalankan share sendiri setiap kamu login ke Windows lewat Task Scheduler, dengan key tetap ([Bagian 14](#14-sync-terjadwal-dan-share-yang-selalu-menyala-di-windows)).
- `trash`: melihat, memulihkan, atau mengosongkan folder `.jalantol-trash` dari sync dua arah dengan `--delete` ([Sync Dua Arah Mac dan Windows](2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md)).
- `drive`: semua hal tentang Google Drive (Bagian C dan D).

Setiap perintah punya bantuan sendiri. Coba `.\jalantol.exe serve --help`, `.\jalantol.exe sync --help`, atau `.\jalantol.exe drive run --help`. Kalau lupa opsi, jangan sungkan memakai `--help`. Saya sendiri juga sering lupa. 😄

---

## 9. Langkah 6 (opsional): Supaya `jalantol` bisa dipanggil dari mana saja

Saat ini kamu harus berada di folder Jalantol dan mengetik `.\jalantol.exe`. Supaya cukup mengetik `jalantol` dari folder mana pun, tambahkan foldernya ke variabel **PATH** milik user kamu:

```powershell
$folder = "$env:LOCALAPPDATA\Programs\Jalantol"
$path = [Environment]::GetEnvironmentVariable("Path", "User")
if (($path -split ';') -notcontains $folder) {
    [Environment]::SetEnvironmentVariable("Path", "$path;$folder", "User")
}
```

Lalu **tutup semua jendela PowerShell dan buka lagi**. PATH baru hanya terbaca oleh jendela baru. Uji dengan:

```powershell
jalantol --version
```

Cara klik: tekan **Win**, ketik *environment*, pilih **Edit environment variables for your account** → pilih **Path** → **Edit** → **New** → tempel path folder Jalantol → **OK**.

Perintah di atas hanya mengubah PATH **user kamu**, bukan seluruh sistem, jadi aman dan tidak butuh Administrator. Di sisa artikel saya tetap menulis `.\jalantol.exe` supaya contoh berjalan untuk semua orang. Kalau PATH sudah diatur, kamu boleh mengetik `jalantol` saja.

---

## 10. Bagian A: Berbagi folder lewat browser

Kita coba fitur pertama dulu, karena paling cepat memberi rasa "wah, jalan!": membagikan folder dan membukanya di browser.

### 10.1 Mode baca saja (paling aman)

Misalnya kamu punya folder `D:\Berbagi` berisi foto dan dokumen. Jalankan:

```powershell
.\jalantol.exe serve "D:\Berbagi"
```

Tanpa opsi tambahan, Jalantol membuka share **read-only**: orang lain hanya bisa melihat dan mengunduh, tidak bisa mengubah apa pun. Share juga hanya bisa diakses dari komputer itu sendiri (`127.0.0.1`). Mode ini cocok untuk mencoba-coba.

### 10.2 Mode baca-tulis

Supaya orang lain juga bisa **mengunggah** file ke folder itu, tambahkan `--write`:

```powershell
.\jalantol.exe serve "D:\Berbagi" --write
```

![Output jalantol serve dengan mode read + write, alamat, dan access key contoh](images/2026-12-24-install-jalantol-di-windows/05-serve-berjalan.png)

*Jalantol menampilkan mode share, folder yang dibagikan, alamat untuk dibuka, dan access key. Kunci pada gambar sengaja dibuat sebagai contoh. Kunci milikmu akan acak (48 karakter heksadesimal) dan berbeda setiap kali share dijalankan.*

Arti setiap baris:

- **`read + write`**: mode share. Tanpa `--write`, baris ini tertulis `read only`.
- **`Folder: D:\Berbagi`**: folder yang dibagikan.
- **`Open: http://127.0.0.1:7433/`**: alamat yang dibuka di browser. Port default-nya **7433**.
- **`Access key: ...`**: **kunci akses**. Siapa pun yang tahu kunci ini dan bisa menjangkau alamatnya bisa membuka share. **Perlakukan seperti password.** Setiap kali `serve` dijalankan ulang (tanpa key tetap), kuncinya berganti, jadi kunci lama otomatis tidak berlaku.
- **`Press Ctrl+C to stop.`**: biarkan jendela ini terbuka selama share dipakai. Tekan **Ctrl+C** untuk berhenti (transfer yang sedang berjalan diberi waktu selesai dulu).

### 10.3 Buka di browser

Salin alamat `http://127.0.0.1:7433/` ke browser. Halaman pertama meminta access key:

![Halaman Open shared folder yang meminta access key](images/2026-12-24-install-jalantol-di-windows/06-browser-minta-kunci.png)

*Tempel access key dari terminal, lalu klik **Connect**.*

Setelah terhubung, isi folder langsung terlihat:

![Daftar isi folder Berbagi di browser: Dokumen, Foto Liburan, Inbox, Video, README.txt](images/2026-12-24-install-jalantol-di-windows/07-browser-daftar-file.png)

*Tampilan share mode baca-tulis. Ada tombol **Upload files** dan area **Drop files here** untuk mengunggah dengan drag-and-drop.*

Yang bisa kamu lakukan di sini:

- **Klik folder** untuk masuk ke dalamnya, dan **klik file** (atau ikon unduh di kanan) untuk mengunduhnya.
- **Search this folder** mencari di folder yang sedang dibuka. Centang **Include subfolders in search** untuk ikut mencari di semua subfolder.
- **Centang beberapa file atau folder** (atau klik **Select page**), lalu klik **Download ZIP** untuk mengunduh semuanya sekaligus dalam satu file ZIP.
- **Name A–Z** mengubah urutan berdasarkan nama, ukuran, atau waktu diubah.
- **Upload files** atau drag-and-drop file ke kotak bergaris (hanya mode `--write`). Setiap file yang diunggah, berapa pun ukurannya, diverifikasi SHA-256-nya, lengkap dengan progres kecepatan dan tombol **Cancel**.
- **Disconnect** di kanan atas untuk keluar.

![Isi folder Foto Liburan](images/2026-12-24-install-jalantol-di-windows/08-browser-isi-folder.png)

*Masuk ke subfolder. Navigasi "Home" di atas daftar membantu kembali ke folder induk.*

![Dua foto dicentang di folder Foto Liburan, dengan bar "2 selected" dan tombol Download ZIP](images/2026-12-24-install-jalantol-di-windows/19-browser-pilih-zip.png)

*Dua file dicentang. Klik **Download ZIP** dan browser mengunduh keduanya dalam satu file. **Clear** membatalkan pilihan.*

> 🔐 **Penting soal mode tulis:** `--write` berlaku untuk **seluruh folder yang dibagikan**. Upload lewat browser menolak nama file yang sudah ada, tetapi orang yang memegang kunci bisa mengganti file lewat fitur sync. Kalau kamu hanya ingin *menerima* kiriman, bagikan folder khusus, misalnya `D:\Berbagi\Inbox`, bukan seluruh drive D.

---

## 11. Bagian B: Akses dari HP atau laptop lain dengan Tailscale

Sejauh ini share hanya bisa dibuka dari PC itu sendiri. Untuk membukanya dari HP atau laptop lain, Jalantol memakai **Tailscale**.

### 11.1 Kenapa Tailscale, bukan Wi-Fi biasa?

Jalantol **tidak memakai HTTPS**. Ia mengandalkan enkripsi Tailscale. Tailscale membuat jaringan privat (*tailnet*) di antara perangkat-perangkatmu, dengan setiap koneksi terenkripsi end-to-end (WireGuard), bahkan kalau perangkatnya berbeda kota. Karena itu:

- Jalantol **sengaja tidak mendukung** alamat Wi-Fi biasa (`192.168.x.x`) maupun IPv6.
- **Jangan pernah** membuka port Jalantol ke internet lewat *port forwarding* di router.

### 11.2 Pasang Tailscale

1. Unduh Tailscale untuk Windows dari <https://tailscale.com/download/windows>, install, lalu login. Bisa dengan akun Google, Microsoft, atau GitHub.
2. Pasang juga Tailscale di HP (Play Store atau App Store) atau di laptop yang akan mengakses, lalu **login dengan akun yang sama**.
3. Pastikan keduanya berstatus *Connected*. Alamat Tailscale PC kamu (diawali `100.`) bisa dilihat dengan:

```powershell
tailscale ip -4
```

### 11.3 Jalankan share untuk tailnet

Tambahkan `--tailscale`:

```powershell
.\jalantol.exe serve "D:\Berbagi" --tailscale
```

Baris `Open:` sekarang menampilkan alamat Tailscale, misalnya `http://100.64.0.10:7433/`, bukan lagi `127.0.0.1`.

> 🧱 **Windows Firewall:** saat pertama kali Jalantol mendengarkan di alamat jaringan, Windows Defender Firewall bisa menanyakan izin. Izinkan, minimal untuk jaringan **Private**. Kalau tidak sengaja menolak, buka **Windows Security → Firewall & network protection → Allow an app through firewall**, lalu izinkan `jalantol.exe`.

### 11.4 Buka dari HP

Di HP (Tailscale dalam keadaan aktif), buka browser, ketik **alamat persis** dari baris `Open:`, lalu masukkan access key. Tampilannya otomatis menyesuaikan layar kecil:

<p align="center">
  <img src="images/2026-12-24-install-jalantol-di-windows/09-browser-di-hp.png" width="300" alt="Tampilan Jalantol di layar HP">
</p>

*Tampilan yang sama di lebar layar HP. Foto di PC bisa diunduh ke HP, dan dengan `--write` foto dari HP bisa dikirim ke PC.*

> ⏰ **Soal sleep dan baterai:** selama `jalantol serve` aktif, Jalantol menjaga PC tetap bangun **terus-menerus saat tersambung ke listrik (charger)**. Saat memakai **baterai laptop**, Jalantol hanya menahan sleep selama ada perangkat dengan access key yang benar-benar mengakses share, ditambah 5 menit setelahnya — jadi share yang lupa dimatikan tidak menguras baterai. Layar tetap boleh mati, tetapi **menutup lid laptop** tetap bisa membuatnya tidur. Biarkan lid terbuka dan colokkan charger untuk transfer besar.

### 11.5 Bonus: transfer lewat terminal dari laptop lain

Kalau di komputer kedua juga terpasang Jalantol, kamu bisa bekerja tanpa browser. Ganti `studio-pc` dengan nama perangkat Tailscale atau alamat `100.x.y.z` milik PC:

```powershell
.\jalantol.exe devices                                  # lihat perangkat di tailnet kamu
.\jalantol.exe key save studio-pc                       # opsional: simpan key di Credential Manager
.\jalantol.exe ls studio-pc                             # lihat isi share
.\jalantol.exe get studio-pc "Dokumen/catatan-rapat.docx" .\catatan.docx
.\jalantol.exe sync studio-pc D:\Salinan --dry-run      # pratinjau sinkronisasi
.\jalantol.exe sync studio-pc D:\Salinan                # jalankan sinkronisasi
```

Kalau kamu belum memakai `key save`, terminal akan menanyakan access key secara tersembunyi (`Access key (input hidden):`). Perhatikan bahwa path di sisi remote memakai **garis miring biasa** (`/`). Secara default `sync` hanya **menambah** file yang belum ada, tidak menimpa, dan **tidak pernah menghapus**.

Contoh lengkap sync satu arah (termasuk delta checkpoint besar dan `--max-change`) ada di [Memindahkan Hasil Training dari DGX Spark ke PC Windows](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md), dan contoh sync dua arah (termasuk konflik, `--keep-local`, dan `--delete` ke `.jalantol-trash`) ada di [Sync Dua Arah Mac dan Windows](2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md).

### 11.6 Tanpa terminal: share dari aplikasi desktop

Belum nyaman dengan PowerShell? Aplikasi desktop `jalantol-desktop.exe` bisa menjalankan share untukmu dalam beberapa klik. Syaratnya sama: `jalantol.exe` harus ada di folder yang sama dengan `jalantol-desktop.exe`.

1. Buka `jalantol-desktop.exe`, lalu klik tab **Share a folder** di bagian atas.
2. Klik **Browse** dan pilih folder yang mau dibagikan, misalnya `D:\Berbagi`. Seluruh drive (`D:\`) dan folder data Jalantol sendiri sengaja ditolak.
3. Centang **Reachable from my Tailscale devices** kalau folder ini mau dibuka dari HP atau laptop lain. Kalau tidak dicentang, share hanya bisa dibuka dari PC ini — cocok untuk coba-coba.
4. Centang **Allow uploads and replacements** hanya kalau kamu memang mau menerima file. Ingat, izin tulis berlaku untuk **seluruh folder**.
5. *(Opsional, untuk share jangka panjang)* Centang **Keep the same access key next time** supaya key-nya disimpan di Windows Credential Manager dan tidak berubah saat share dimulai ulang — sangat berguna untuk perangkat lain yang sync terjadwal. Kalau dicentang, share tetap memakai port 7433.
6. *(Opsional)* Centang **Share this folder again when Jalantol starts** (butuh poin 5 aktif). Digabungkan dengan **Launch Jalantol when I sign in** di tab *Drive backup*, share akan otomatis menyala lagi setelah PC restart dengan key yang sama.
7. Klik **Start sharing →**.

<p align="center">
  <img src="images/2026-12-24-install-jalantol-di-windows/17-desktop-share-pilih-folder.png" width="85%" alt="Halaman Share a folder di aplikasi desktop Jalantol 0.8.6 dengan folder D:\Berbagi dan semua pilihan akses termasuk key tetap dan mulai ulang otomatis">
</p>

*Tab **Share a folder** di Jalantol 0.8.6. Saat Tailscale dicentang, aplikasi mengingatkan soal firewall Windows.*

Setelah share jalan, kamu langsung melihat **Address** dan **Access key**, lengkap dengan tombol **Copy**. Key disembunyikan dulu; klik **Show** kalau perlu membacanya. Tombol **Open** membuka share itu di browser PC ini.

<p align="center">
  <img src="images/2026-12-24-install-jalantol-di-windows/18-desktop-share-berjalan.png" width="85%" alt="Share yang sedang berjalan di aplikasi desktop, dengan alamat contoh 100.64.0.10:7433, access key tersembunyi, dan tombol Stop sharing">
</p>

*Alamat di gambar hanya contoh. Di PC kamu, alamatnya adalah IP Tailscale milik PC itu sendiri.*

Beberapa hal penting soal share di aplikasi desktop:

- **Firewall Windows.** Saat pertama kali share lewat Tailscale, pilih **Allow** untuk *private networks*. Kalau terlanjur menolak, izinkan `jalantol.exe` di *Windows Security → Firewall & network protection → Allow an app through firewall*.
- **Menutup jendela tidak menghentikan share.** Aplikasi pindah ke system tray (ikon dekat jam). Di menu tray ada baris seperti *Stop sharing Berbagi (read + write)* untuk menghentikannya tanpa membuka jendela.
- **Kunci otomatis setelah 15 menit tidak dipakai.** Halaman share menyembunyikan alamat dan key sampai kamu klik **Unlock** dan masuk dengan Windows Hello atau PIN Windows (berlaku walau kamu tidak memakai Google Drive). Key juga kembali menjadi titik-titik setiap kali kamu pindah jendela. Tombol **Stop sharing** tetap bisa dipakai walau terkunci.
- **Memensiunkan key tetap.** Hilangkan centang **Keep the same access key next time** saat memulai share berikutnya; key lama tidak berlaku lagi dan share membuat key baru.

Penjelasan lengkap skenario HP dan desktop ada di [Bagikan Folder dalam Dua Klik](2026-12-25-0230-blog-bagikan-folder-dua-klik-aplikasi-desktop.md).

### 11.7 Tanpa terminal: sync dari aplikasi desktop

Kamu juga tidak perlu PowerShell untuk menyinkronkan folder dari atau ke komputer lain (seperti Mac, PC kantor, atau DGX Spark). Klik tab **Sync a folder** di bagian atas `jalantol-desktop.exe`:

<p align="center">
  <img src="images/2026-12-24-install-jalantol-di-windows/20-desktop-sync-folder.png" width="85%" alt="Tab Sync a folder di aplikasi desktop Windows menampilkan alamat share, key tersimpan di Windows Credential Manager, mode Two-way, sync deletions, jadwal per jam, dan hasil sync">
</p>

*Tab **Sync a folder**. Semua opsi `jalantol sync` tersedia di satu halaman.*

Langkahnya:

1. **Choose the share:** masukkan alamat share (misalnya `100.64.0.10` atau nama Tailscale perangkatnya; tambahkan `:port` kalau bukan 7433). Tempel access key sekali, lalu klik **Save key** — Jalantol mengujinya lalu menyimpannya di **Windows Credential Manager**.
2. **Choose a folder here:** klik **Browse** dan pilih folder di PC ini (misalnya `D:\Proyek`).
3. **Choose how:** pilih salah satu mode:
   - **Two-way:** kedua komputer sama-sama mengedit isi folder. Kamu juga bisa mencentang **Sync deletions** (file yang dihapus di satu sisi dipindahkan ke `.jalantol-trash` di sisi lain selama 30 hari). Kalau kedua sisi mengedit file yang sama, muncul tombol **Keep mine** dan **Keep theirs** di bawah hasil sync.
   - **Copy from the share to here:** satu arah dari share ke PC ini (bisa centang **Replace files that differ** untuk memperbarui file yang berubah).
   - **Send from here to the share:** satu arah dari PC ini ke share (share tujuan harus mengaktifkan mode tulis).
4. Klik **Preview** dulu untuk melihat rencana tanpa mengubah file apa pun, lalu klik **Sync now** (ada tombol **Stop the sync** di tengah jalan, dan file yang sudah selesai tetap tersimpan).
5. Centang **Sync every hour in the background** kalau ingin Windows menjalankannya otomatis setiap jam selama kamu login — bahkan saat jendela Jalantol ditutup.

---

## 12. Bagian C: Backup ke Google Drive dengan aplikasi desktop

Sekarang fitur yang paling banyak ditanyakan: **backup otomatis ke Google Drive**. Untuk pemula, cara termudah adalah tab **Drive backup** di `jalantol-desktop.exe`.

### 12.1 Konsep singkat

- Jalantol meng-upload folder pilihanmu ke **My Drive / Jalantol / *nama-perangkat* / *tujuan***.
- Jalantol memakai izin Google bernama **`drive.file`**: aplikasi **hanya bisa melihat file yang dibuatnya sendiri**. Ia tidak bisa membaca isi Google Drive kamu yang lain.
- Karena Jalantol bukan layanan cloud, **kamu memakai "kunci aplikasi" Google milikmu sendiri** (*OAuth client*). Ini memang yang paling merepotkan untuk pemula, tapi cukup dilakukan sekali. Ikuti pelan-pelan, ya.

### 12.2 Membuat OAuth client di Google Cloud (sekali saja)

1. Buka <https://console.cloud.google.com/> dan login dengan akun Google yang akan dipakai untuk backup.
2. **Buat project baru:** klik pemilih project di bagian atas → **New Project** → beri nama, misalnya `jalantol-backup` → **Create**. Pastikan project ini yang aktif.
3. **Aktifkan Google Drive API:** menu **APIs & Services → Library** → cari **Google Drive API** → **Enable**.
4. **Atur OAuth consent screen** (layar izin Google, istilah di konsol bisa sedikit berbeda dari waktu ke waktu):
   - Menu **APIs & Services → OAuth consent screen** (di konsol baru bernama **Google Auth Platform**).
   - Isi nama aplikasi bebas, misalnya `Jalantol Pribadi`, plus email kamu.
   - Pilih tipe pengguna **External**.
   - Selama aplikasi berstatus **Testing**, tambahkan **email kamu sendiri** sebagai **Test user**. Ini wajib, kalau tidak login akan ditolak.
5. **Buat kredensial:** menu **Credentials → Create Credentials → OAuth client ID** → **Application type: Desktop app** → beri nama → **Create**.
6. Klik **Download JSON**. File bernama seperti `client_secret_xxxx.apps.googleusercontent.com.json` akan terunduh.

> 🔑 **Simpan file JSON ini baik-baik**, misalnya di `Documents`. **Jangan** taruh di folder yang akan di-backup atau dibagikan, dan jangan kirim ke siapa pun. Pakai **akun Google dan OAuth client yang sama** untuk semua perangkat dan untuk selamanya, karena backup lama terikat ke keduanya.

> ⏳ **Info penting soal status Testing:** Google membatasi sesi login aplikasi berstatus *Testing* dengan izin ini sekitar **tujuh hari**. Kalau suatu hari backup berhenti dan Jalantol meminta login ulang, itu normal. Cukup hubungkan ulang Google seperti di langkah berikut.

### 12.3 Membuka aplikasi desktop

Klik dua kali **`jalantol-desktop.exe`** di folder Jalantol. Kalau muncul SmartScreen, lihat [Langkah 4](#7-langkah-4-menghadapi-peringatan-windows-smartscreen). Kamu akan disambut layar setup tab **Drive backup**:

![Layar setup Jalantol desktop 0.8.6 dengan tiga tab di atas: Drive backup, Share a folder, dan Sync a folder](images/2026-12-24-install-jalantol-di-windows/10-desktop-setup-awal.png)

*Layar setup awal di Jalantol 0.8.6. Perhatikan tiga tab di atas dan nama perangkat yang otomatis menyarankan nama komputermu (di contoh `laptop-budi`).*

> 📸 *Catatan jujur tentang screenshot dashboard di Bagian C:* gambar dashboard Drive (`12` sampai `16`) diambil dari halaman aplikasi yang sama persis, tetapi dijalankan di lingkungan uji kami yang memakai **server Google simulasi**. Karena itu angka seperti "6.42 TB of 20 TB" dan nama file contoh bukan akun sungguhan.

**Langkah 1: Google Drive**

- Klik **Connect Google Drive** lalu pilih file JSON tadi, atau **seret file JSON ke kotak bergaris**.
- Browser terbuka ke halaman login Google. Pilih akunmu. Karena aplikasinya masih *Testing*, Google akan memperingatkan bahwa aplikasi belum diverifikasi. Itu wajar, karena aplikasinya buatanmu sendiri. Klik **Continue**, lalu izinkan akses.
- Kembali ke aplikasi. Kotak Google Drive berubah menjadi **✓ Saved Google sign-in**. Pada koneksi pertama, aplikasi juga menampilkan **Recovery code** untuk kunci vault lokalmu — catat dan simpan offline!

**Langkah 2: Choose folders**

- **Device name**: nama unik dan **stabil** untuk komputer ini, misalnya `laptop-budi` atau `pc-rumah`. Jalantol otomatis menyarankan nama PC-mu supaya tidak bentrok dengan perangkat lain. Jangan diganti-ganti setelah mulai backup, karena backup dikelompokkan berdasarkan nama ini.
- **Backup source**: klik **Browse**, lalu pilih folder yang ingin di-backup, misalnya `D:\Dokumen Penting`.
- **Restore destination**: folder **terpisah** untuk menampung hasil restore, misalnya `D:\Jalantol-Restores`. Folder ini **tidak boleh berada di dalam** folder sumber.

![Layar setup yang sudah terisi: sign-in tersimpan, nama perangkat, folder sumber dan folder restore](images/2026-12-24-install-jalantol-di-windows/11-desktop-setup-terisi.png)

*Setup yang sudah lengkap. Status di kanan atas berubah menjadi **Sign-in saved**, dan di bagian bawah juga ada **Restore from a recovery kit (new computer)** kalau kelak kamu pindah ke PC baru.*

Opsi tambahan:

- **Encryption and paired devices**: untuk enkripsi dan menghubungkan beberapa komputer. **Lewati dulu** untuk percobaan pertama. Kalau kelak ingin enkripsi, baca dulu [Backup Google Drive dan restore setelah laptop hilang](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) atau `Guide\README.md`, karena kehilangan kunci enkripsi berarti backup tidak bisa dibuka.
- **Launch Jalantol when I sign in**: centang supaya Jalantol otomatis berjalan setiap kamu login ke Windows. Saran saya: centang **setelah** percobaan pertama berhasil.

Klik **Open dashboard →**.

### 12.4 Mengenal dashboard

![Dashboard Drive uploads: kapasitas Google Drive, antrean upload, kecepatan upload, dan anggaran harian](images/2026-12-24-install-jalantol-di-windows/13-dashboard-utama.png)

*Dashboard utama: kapasitas Google Drive, antrean upload, kecepatan upload, dan anggaran harian. Menu di kiri berisi semua fitur.*

Menu-menu yang paling penting untuk pemula:

| Menu | Gunanya |
| --- | --- |
| **Transfers** | Antrean upload, tombol **New upload**, dan **Pause all**. |
| **Drive history** | Semua versi yang sudah ter-upload, termasuk tombol **Restore** dan **Verify**. |
| **Schedules** | Mengatur backup terjadwal, misalnya setiap malam. |
| **Recovery** | Mengecek salinan di Drive, menjalankan **Test restore**, dan mengekspor *recovery kit*. |
| **Settings** | Jumlah worker, batas kecepatan, pengaman sesi, verifikasi bulanan, dan lainnya. |

> 🛡️ **Perlindungan bawaan:** saat meng-upload, Jalantol memiliki **penjaga ransomware** (*ransomware guard*). Kalau tiba-tiba sebagian besar file di folder berubah serentak, header file rusak/terenkripsi, atau muncul file catatan tebusan di banyak subfolder, upload otomatis **ditahan** dan notifikasi Windows muncul, sehingga snapshot bersih terakhirmu di Google Drive tetap aman. Penjelasan lengkapnya ada di [Selamat dari Ransomware](2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md).
>
> Untuk aksi sensitif seperti mengekspor *recovery kit*, melihat *recovery code*, atau membuka kunci dashboard, Windows Hello / PIN akan muncul dan **menyebut nama aksi yang diminta** secara jelas sebelum dijalankan.

### 12.5 Backup pertama kamu

**Mulailah dengan folder kecil.** Serius, ini saran terpenting di Bagian C.

1. Klik **New upload**.
2. Pilih perangkat sumber, file atau folder (**Entire approved folder** untuk seluruh folder), nama tujuan di Drive, dan waktu (**Now** untuk sekali jalan sekarang).
3. Klik **Preview**. Jalantol membaca isi folder dan menampilkan ringkasan: jumlah file, total ukuran, file yang identik, file yang dikecualikan, dan lokasi tujuan di Drive.

![Jendela New upload berisi ringkasan preview: jumlah file, ukuran, dan tujuan di My Drive](images/2026-12-24-install-jalantol-di-windows/15-dashboard-preview.png)

*Hasil preview sebelum upload. Periksa jumlah file dan tujuannya, lalu klik **Queue upload**.*

4. Kalau ringkasannya sudah benar, klik **Queue upload**.
5. Pantau progresnya di **Transfers**. Saat semuanya selesai, statusnya menjadi **Queue complete**.

![Dashboard setelah antrean selesai dengan status Queue complete](images/2026-12-24-install-jalantol-di-windows/16-dashboard-progres.png)

*Antrean selesai. Di folder Google Drive kamu sekarang ada folder **Jalantol** berisi backup-nya.*

### 12.6 Wajib: uji restore!

Pepatah para admin sistem: ***backup yang belum pernah di-restore belum terbukti bisa di-restore.***

1. Buka **Drive history**, pilih satu file, lalu klik **Restore**. Jalantol mengunduh file itu ke folder restore, lalu memeriksa SHA-256-nya sebelum menaruhnya. File yang sudah ada **tidak pernah ditimpa**.
2. Buka folder restore di File Explorer dan pastikan filenya bisa dibuka dengan normal.
3. Coba juga **Recovery → Test restore** (memulihkan satu file kecil dari ujung ke ujung) dan **Verify contents** (mengunduh sebagian backup sungguhan dari Drive dan memverifikasinya tanpa menyimpan salinannya).

> 📚 Ingin lebih dalam, termasuk enkripsi, jadwal malam, recovery kit, dan cara memulihkan semuanya di laptop baru? Baca [Backup Google Drive dan restore setelah laptop hilang](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md).

### 12.7 Tray dan menutup aplikasi

- Menutup jendela desktop **tidak menghentikan backup**. Aplikasi bersembunyi ke **system tray**, di pojok kanan bawah dekat jam. Klik tanda `^` kalau ikonnya tidak terlihat.
- Untuk benar-benar berhenti, klik kanan ikon tray → **Quit and stop agent**. Jalantol akan membiarkan upload mencapai titik aman (*checkpoint*) dulu sebelum berhenti, jadi upload besar bisa dilanjutkan nanti.
- Pengaturan desktop tersimpan di `%LOCALAPPDATA%\.jalantol\Drive\desktop.json`, sehingga saat dibuka lagi aplikasi langsung melanjutkan jadwal yang ada.

> 🔐 **Kunci-kunci yang harus kamu simpan** (idealnya di password manager):
>
> - **Recovery code**: dibuat bersama kunci vault lokal dan ditampilkan setelah Google terhubung pertama kali; `jalantol drive unlock --show-recovery-code` menampilkannya lagi kapan saja setelah verifikasi Windows Hello/PIN. Simpan offline.
> - **Kunci enkripsi backup**, kalau kamu mengaktifkan enkripsi.
> - **File OAuth JSON**.
> - **Recovery kit**: ekspor dari menu **Recovery** (atau aktifkan *Keep a recovery kit on Drive*), lalu simpan salinannya di luar komputer ini.
>
> Tanpa kunci yang benar, backup terenkripsi tidak bisa dibuka oleh siapa pun, termasuk kami.

---

## 13. Bagian D: Backup Google Drive lewat terminal (alternatif)

Lebih suka terminal, atau ingin menjalankan Jalantol di mesin tanpa layar? Semua fitur aplikasi desktop juga tersedia lewat `jalantol.exe`.

**1. Login Google (sekali per komputer):**

```powershell
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.apps.googleusercontent.com.json"
```

Browser akan terbuka untuk login dan memberi izin, sama seperti di aplikasi desktop.

**2. Jalankan agent backup:**

```powershell
.\jalantol.exe drive run "D:\Dokumen Penting" --device pc-rumah --restore-dir "D:\Jalantol-Restores"
```

Penjelasan opsinya:

- `"D:\Dokumen Penting"`: folder sumber yang diizinkan untuk di-upload.
- `--device pc-rumah`: nama perangkat yang unik dan stabil.
- `--restore-dir`: folder terpisah untuk hasil restore.

Terminal akan mencetak **alamat dashboard** (default di `127.0.0.1`, port **7440**) dan sebuah **owner key**. Buka alamat itu di browser, lalu masukkan owner key-nya:

![Halaman login dashboard Drive uploads yang meminta owner key](images/2026-12-24-install-jalantol-di-windows/12-dashboard-login.png)

*Dashboard versi browser meminta **owner key** dari terminal. Kunci ini berbeda dari access key fitur berbagi folder, dan berganti setiap kali agent dijalankan.*

Setelah login, tampilan dan cara pakainya sama persis dengan [Bagian 12.4](#124-mengenal-dashboard) dan seterusnya.

> ⚠️ Owner key memberi kendali penuh atas backup. Jangan bagikan, dan gunakan tombol kunci di dashboard sebelum meninggalkan browser di komputer bersama. **Ctrl+C** di terminal menghentikan agent dengan aman.

**Tips terminal lainnya:**

- `.\jalantol.exe drive run --help` menampilkan semua opsi: `--tray`, `--open`, `--encrypt`, `--tailscale`, dan lain-lain.
- `.\jalantol.exe drive status --device pc-rumah --check` memeriksa apakah ada upload yang ditahan penjaga ransomware, backup yang terhapus di Drive, atau verifikasi yang gagal (keluar dengan kode `6` kalau ada yang perlu perhatian).
- `.\jalantol.exe drive logout` menghapus login Google lokal. File di Drive tidak ikut terhapus.
- Script `scripts\windows-drive.ps1` di repository bisa membuat shortcut startup dan menu klik kanan **Preview in Jalantol Drive** di Explorer. Script ini hanya bekerja kalau dijalankan secara eksplisit, dan tidak pernah menyimpan kunci.

---

## 14. Sync terjadwal dan share yang selalu menyala di Windows

Di Jalantol 0.8.6, kamu tidak harus selalu membuka jendela PowerShell untuk sync rutin atau share yang selalu hidup. Semuanya bisa dijalankan di belakang layar lewat **Task Scheduler** dan **Windows Credential Manager**.

### 14.1 Sync terjadwal dari komputer lain

Kalau PC Windows kamu rutin mengambil atau menyinkronkan folder dari komputer lain (misalnya Mac atau DGX Spark), simpan key share-nya sekali lalu jadwalkan:

```powershell
.\jalantol.exe key save 100.64.0.10
.\jalantol.exe sync 100.64.0.10 D:\Salinan --replace --schedule 1h
.\jalantol.exe sync 100.64.0.10 D:\Salinan --schedule-status
```

- `key save` meminta key secara tersembunyi, mengujinya ke share, lalu menyimpannya di **Windows Credential Manager**. Perintah `ls`, `get`, `send`, dan `sync` otomatis memakainya.
- `--schedule 1h` mendaftarkan task tersembunyi di Task Scheduler (folder **Jalantol**) yang berjalan setiap jam selama kamu login, dan mengejar jadwal yang terlewat saat PC bangun dari sleep. Log ringkasnya disimpan di `%LOCALAPPDATA%\.jalantol\logs`.
- `.\jalantol.exe schedules` menampilkan semua jadwal sync di PC ini, `--unschedule` menghapus jadwal, dan `.\jalantol.exe key forget 100.64.0.10` menghapus key-nya.

### 14.2 Share yang selalu menyala di Windows

Kalau PC Windows ini yang membagikan folder supaya komputer lain bisa sync kapan saja, jalankan sebagai service Task Scheduler dengan **key tetap**:

```powershell
.\jalantol.exe service install "D:\Berbagi"
.\jalantol.exe service status
```

![Output jalantol service install dan service status di Windows PowerShell: membuat task Jalantol\Share share di Task Scheduler, mencetak access key sekali, dan menampilkan status Running beserta sidik jari key](images/2026-12-24-install-jalantol-di-windows/21-windows-service.png)

*`service install` membuat task `Jalantol\Share share` di Task Scheduler, mencetak access key **sekali** saat dibuat, dan langsung menyalakannya. `service status` memeriksa keadaannya beserta sidik jari key tanpa membocorkan key-nya.*

Beberapa hal penting tentang `jalantol service` di Windows:

- Task menyala setiap kamu **login ke Windows**, dan otomatis dinyalakan ulang dalam 5 menit kalau berhenti. Selama PC dicolok charger, PC dijaga tetap bangun; saat baterai, hanya saat share benar-benar dipakai.
- Untuk share yang bisa menerima kiriman, tambahkan `--write`. Untuk menjalankan lebih dari satu share di PC yang sama, beri nama dan port berbeda, misalnya `--name datasets --port 7434 --write`.
- Untuk melihat key lagi: `.\jalantol.exe service status --show-key`. Untuk mengganti key: jalankan `service install` lagi dengan `--new-key`.
- Untuk berhenti dan menghapusnya: `.\jalantol.exe service uninstall` (di 0.8.6, perintah ini langsung menghentikan proses share sekaligus menghapus task dan file key-nya).
- Pastikan Jalantol sudah berada di folder permanen (`%LOCALAPPDATA%\Programs\Jalantol`), bukan di Downloads, karena Task Scheduler menjalankan file `.exe` tepat dari lokasi itu.

Panduan mendalam soal share yang selalu menyala di Linux (DGX Spark) dan sync otomatis di Windows ada di [Share DGX Spark yang Selalu Hidup](2026-12-24-2335-blog-share-dgx-spark-selalu-hidup-dengan-systemd.md).

---

## 15. Update ke versi baru

Karena Jalantol portable, update berarti **mengganti file `.exe`**. Urutannya:

1. **Kalau memakai Drive:** selesaikan atau pause transfer, lalu **ekspor recovery kit** dengan versi lama dari menu **Recovery**.
2. **Hentikan semua proses Jalantol:**
   - Klik kanan ikon tray → **Quit and stop agent**.
   - Tutup semua jendela `serve` dengan Ctrl+C.
   - Kalau kamu memakai `jalantol service install`, hentikan dulu sementara (atau jalankan ulang `service install` setelah mengganti `.exe` supaya share berjalan dengan versi baru).
3. **Cadangkan folder state** `%LOCALAPPDATA%\.jalantol\Drive` dengan menyalin seluruh isinya ke tempat lain. Lakukan ini **saat Jalantol sudah berhenti**.
4. Unduh ZIP versi baru, **cek SHA-256-nya** ([Langkah 2](#5-langkah-2-pastikan-file-unduhan-asli-cek-sha-256)), ekstrak, `Unblock-File`, lalu timpa kedua `.exe` di `%LOCALAPPDATA%\Programs\Jalantol`.
5. Jalankan lagi dengan **nama perangkat, folder sumber, folder restore, akun Google, dan pengaturan enkripsi yang sama**.
6. Uji upload dan restore kecil.

Selalu baca catatan rilis dan bagian *Upgrading* di `Guide\README.md` sebelum update, karena beberapa versi punya langkah khusus. Misalnya, upgrade dari 0.7.0 ke 0.8.x meng-upgrade katalog Drive di tempat dan menjalankan pemeriksaan katalog penuh (kembali ke versi 0.7.x setelahnya tidak didukung). Dari 0.8.4 ke 0.8.5+, file cache dan riwayat `sync` otomatis dipindahkan dari dalam folder yang disinkronkan ke folder data Jalantol pada sync pertama.

---

## 16. Cara uninstall yang bersih

Jalantol tidak muncul di **Apps & features** karena tidak memakai installer. Cara menghapusnya:

1. **Hentikan Jalantol:** klik kanan tray → **Quit and stop agent**, dan tutup semua jendela `serve`.
2. **Matikan startup, jadwal, dan service:**
   - Hilangkan centang **Launch Jalantol when I sign in** di aplikasi desktop.
   - Hapus share otomatis dengan `.\jalantol.exe service uninstall` (untuk setiap `--name` yang pernah dipasang).
   - Cek dan hapus sync terjadwal lewat `.\jalantol.exe schedules` lalu `.\jalantol.exe sync HOST FOLDER --unschedule`, dan hapus key tersimpan lewat `.\jalantol.exe key list` lalu `.\jalantol.exe key forget HOST`.
   - Kalau memakai `scripts\windows-drive.ps1`, jalankan ulang dengan `-Uninstall`.
3. **(Opsional) Logout Google:**

   ```powershell
   .\jalantol.exe drive logout
   ```

4. **Hapus folder program:** `%LOCALAPPDATA%\Programs\Jalantol`.
5. **(Opsional, hati-hati!) Hapus data lokal:** `%LOCALAPPDATA%\.jalantol`. Folder ini berisi katalog backup, log, dan riwayat sync. **Kalau masih ingin me-restore backup lama, simpan dulu salinannya beserta semua kuncimu**, atau pastikan kamu punya recovery kit.
6. **(Opsional) Cabut akses Google:** buka <https://myaccount.google.com/permissions>, lalu hapus aplikasi OAuth buatanmu.
7. **(Opsional) Hapus Jalantol dari PATH** kalau kamu menambahkannya di Langkah 6.

File yang sudah ter-upload ke Google Drive **tetap aman** di folder `Jalantol` di Drive kamu. Uninstall tidak menyentuhnya.

---

## 17. Troubleshooting: masalah yang sering ditanyakan

| Gejala | Penyebab dan solusi |
| --- | --- |
| `.\jalantol.exe : The term ... is not recognized` | Kamu tidak berada di folder Jalantol. Jalankan `Set-Location "$env:LOCALAPPDATA\Programs\Jalantol"` dulu, atau tambahkan ke PATH ([Langkah 6](#9-langkah-6-opsional-supaya-jalantol-bisa-dipanggil-dari-mana-saja)). |
| Mengetik `jalantol` tidak dikenali padahal PATH sudah diatur | Tutup dan buka ulang PowerShell. PATH baru hanya terbaca oleh jendela baru. |
| Muncul layar biru "Windows protected your PC" | Normal, karena build belum ditandatangani. Verifikasi SHA-256, lalu **More info → Run anyway** atau `Unblock-File` ([Langkah 4](#7-langkah-4-menghadapi-peringatan-windows-smartscreen)). |
| Aplikasi desktop tidak muncul atau langsung tertutup | Pastikan **WebView2 Runtime** terpasang, dan `jalantol.exe` berada di folder yang sama dengan `jalantol-desktop.exe`. Jangan jalankan dari dalam ZIP. |
| Alamat di baris `Open:` diawali `127.0.0.1` dan tidak bisa dibuka dari HP | Itu alamat lokal. Jalankan ulang dengan `--tailscale` (atau centang *Reachable from my Tailscale devices* di aplikasi desktop). |
| Browser di HP tidak bisa terhubung | Pastikan Tailscale aktif di **kedua** perangkat dengan akun yang sama, PC menyala dan tidak sleep, share masih berjalan, dan Windows Firewall mengizinkan `jalantol.exe` pada jaringan *Private*. Coba `tailscale ping <nama-pc>`. |
| "Invalid key" | Kunci berganti setiap kali `serve` dijalankan ulang (kecuali memakai key tetap lewat `service install` atau *Keep the same access key next time*). Salin kunci terbaru dari host, lalu simpan lagi dengan `key save`. |
| Tombol **Upload files** tidak ada | Share dijalankan tanpa `--write`. Hentikan, lalu jalankan ulang dengan `--write` (atau centang *Allow uploads and replacements* di desktop). |
| `--schedule` atau `service install` memberi peringatan soal folder Downloads | Pindahkan Jalantol dulu ke `%LOCALAPPDATA%\Programs\Jalantol` ([Langkah 3.2](#62-pindahkan-ke-folder-permanen)), lalu jalankan ulang perintahnya dari sana supaya task tidak rusak saat Downloads dibersihkan. |
| Task Scheduler menunjukkan **Last Run Result** `(0x0)` padahal sync gagal | Task tersembunyi (`conhost.exe --headless`) selalu melaporkan `0` ke Task Scheduler. Cek hasil sebenarnya dengan `.\jalantol.exe sync HOST FOLDER --schedule-status` atau baca log-nya. |
| Port 7433 atau 7440 sudah dipakai | Pakai port lain, misalnya `--port 7434`. Aplikasi desktop otomatis memilih port bebas untuk Drive (7440) dan share sementara, tetapi share dengan *Keep the same access key* tetap meminta port 7433. |
| Login Google gagal "access blocked" atau "not a test user" | Tambahkan email kamu sebagai **Test user** di OAuth consent screen ([Bagian 12.2](#122-membuat-oauth-client-di-google-cloud-sekali-saja)). |
| Backup berhenti setelah sekitar seminggu dan meminta login ulang | Batas sesi aplikasi berstatus *Testing* di Google. Hubungkan ulang Google, lalu jalankan agent lagi. |
| Antivirus menghapus `jalantol.exe` | Kemungkinan *false positive*. Cek SHA-256 ZIP aslinya. Kalau cocok, kembalikan file dari karantina, tambahkan pengecualian, dan laporkan ke vendor antivirus. |

Masih buntu? Buka Issue di GitHub. Sertakan **versi Jalantol** (`jalantol --version`), **versi Windows**, **perintah yang kamu jalankan**, dan **pesan error lengkap**. Tolong **hapus access key, owner key, isi file OAuth JSON, dan kunci apa pun** sebelum memposting.

---

## 18. Penutup

Selamat! Kalau kamu mengikuti sampai sini, kamu sudah:

- ✅ mengunduh Jalantol dari sumber resmi dan **memverifikasi keasliannya** dengan SHA-256,
- ✅ menaruhnya di folder yang rapi dan (opsional) menambahkannya ke PATH,
- ✅ memahami kenapa SmartScreen muncul dan cara aman melewatinya,
- ✅ membagikan folder ke browser (lokal maupun lewat Tailscale) dan menyinkronkan folder — baik lewat PowerShell maupun aplikasi desktop,
- ✅ membuat OAuth client Google sendiri, menjalankan backup pertama, dan **menguji restore**,
- ✅ mengenal `key save`, `--schedule`, dan `service install` supaya share dan sync berjalan otomatis di Windows.

Langkah lanjutan yang bisa kamu jelajahi:

- **Backup terenkripsi dan pemulihan setelah laptop hilang:** [Backup Google Drive dan restore](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md).
- **Perlindungan dari ransomware:** [Selamat dari Ransomware](2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md).
- **Sinkronisasi dua arah dengan Mac atau PC lain:** [Sync Dua Arah Mac dan Windows](2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md).
- **Sync hasil training dari DGX Spark:** [Memindahkan Hasil Training dari DGX Spark ke PC Windows](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md).

Satu pesan terakhir dari saya sebagai pengembang: **selalu mulai dengan folder kecil, uji restore, dan simpan salinan independen** untuk data yang benar-benar penting. Jangan jadikan satu aplikasi apa pun, termasuk buatan kami, sebagai satu-satunya salinan datamu.

Kalau tutorial ini membantu, bagikan ke teman yang juga butuh. Kalau ada langkah yang membingungkan, kabari kami supaya artikel ini bisa terus diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.6 di Windows 10/11 x64. Screenshot halaman rilis, cek SHA-256, ekstrak ZIP, `--version`/`--help`, `serve`, dan `service install`/`status` berasal dari perintah yang dijalankan sungguhan dengan arsip rilis resmi `Jalantol-0.8.6-windows-x64.zip` dari GitHub (dengan alamat contoh `100.64.0.10`, folder `D:\Berbagi`, dan key contoh; task uji `service` langsung dicopot sesudahnya). Screenshot halaman desktop (`10`, `11`, `17`, `18`, `20`) adalah halaman aplikasi `web/drive` versi 0.8.6 dengan backend simulasi; dibuat dengan `scripts/docs/windows-install-shots.cjs`. Screenshot berbagi folder lewat browser diambil dari build rilis, dan screenshot dashboard Drive (`12`–`16`) diambil dari lingkungan uji dengan server Google simulasi.*
