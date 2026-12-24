---
title: "Backup ke Google Drive yang Benar-Benar Bisa Dipulihkan: Enkripsi, Jadwal, Uji Restore, dan Recovery Kit"
date: 2026-12-24 20:47
author: Tim pengembang Jalantol
version: Jalantol 0.8.1 (tombol Test restore mulai 0.8.2)
tags: [tutorial, google-drive, backup, restore, enkripsi, windows, pemula]
---

# Backup ke Google Drive yang Benar-Benar Bisa Dipulihkan

Halo lagi, teman-teman komunitas! 👋

Coba jawab jujur: **kapan terakhir kali kamu mencoba me-restore backup-mu?**

Kebanyakan dari kita memasang backup, melihat tulisan "selesai", lalu lupa. Masalahnya baru ketahuan saat laptop dicuri, SSD mati, atau folder terhapus tidak sengaja: ternyata backup-nya tidak lengkap, kuncinya hilang, atau tidak ada yang tahu cara mengembalikannya.

Di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) kita sudah membuat backup pertama ke Google Drive. Artikel ini melanjutkan dari sana, dengan satu tujuan: **membuat backup yang terbukti bisa dipulihkan**, bahkan setelah komputernya hilang.

Yang akan kita bahas:

- Kunci-kunci apa saja yang dipakai Jalantol, dan di mana menyimpannya.
- Backup **terenkripsi** sejak hari pertama.
- **Jadwal** otomatis setiap malam.
- **Membuktikan** backup: cek salinan di Drive, verifikasi isi, dan uji restore.
- Me-restore satu folder, termasuk file yang **sudah kamu hapus**.
- **Recovery kit**: "kotak hitam" untuk memulihkan semuanya di laptop baru.
- Skenario terburuk: laptop hilang, dan bahkan katalognya ikut hilang.

Semua screenshot di artikel ini **asli**: dashboard dan perintah yang benar-benar dijalankan. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

---

## Daftar isi

1. [Prinsip dasar sebelum mulai](#1-prinsip-dasar-sebelum-mulai)
2. [Peta kunci: siapa membuka apa](#2-peta-kunci-siapa-membuka-apa)
3. [Langkah 1: Buat kunci backup dan kunci recovery](#3-langkah-1-buat-kunci-backup-dan-kunci-recovery)
4. [Langkah 2: Jalankan Jalantol dengan kunci di environment](#4-langkah-2-jalankan-jalantol-dengan-kunci-di-environment)
5. [Langkah 3: Backup pertama yang terenkripsi](#5-langkah-3-backup-pertama-yang-terenkripsi)
6. [Langkah 4: Jadwal otomatis setiap malam](#6-langkah-4-jadwal-otomatis-setiap-malam)
7. [Langkah 5: Buktikan backup-nya bisa dipulihkan](#7-langkah-5-buktikan-backup-nya-bisa-dipulihkan)
8. [Langkah 6: Restore folder dari snapshot lama](#8-langkah-6-restore-folder-dari-snapshot-lama)
9. [Langkah 7: Ekspor recovery kit](#9-langkah-7-ekspor-recovery-kit)
10. [Skenario A: laptop hilang, pulihkan di laptop baru](#10-skenario-a-laptop-hilang-pulihkan-di-laptop-baru)
11. [Skenario B: katalog dan recovery kit ikut hilang](#11-skenario-b-katalog-dan-recovery-kit-ikut-hilang)
12. [Checklist bulanan 10 menit](#12-checklist-bulanan-10-menit)
13. [Troubleshooting dan FAQ](#13-troubleshooting-dan-faq)
14. [Contekan](#14-contekan)

---

## 1. Prinsip dasar sebelum mulai

### 1.1 Aturan 3-2-1

Aturan klasik para admin sistem:

- **3** salinan data: data asli plus dua backup.
- **2** jenis media berbeda, misalnya SSD laptop dan harddisk eksternal.
- **1** salinan di lokasi lain, misalnya di cloud.

Jalantol + Google Drive mengisi bagian "**1** salinan di lokasi lain". Untuk data yang benar-benar penting, tetap simpan satu salinan lagi di harddisk eksternal.

### 1.2 Apa yang dilakukan Jalantol, dan apa yang tidak

| Jalantol **melakukan** | Jalantol **tidak** melakukan |
| --- | --- |
| Meng-upload folder pilihanmu ke **My Drive / Jalantol / *nama-perangkat* / *tujuan***. | Membaca isi Google Drive kamu yang lain. Izin `drive.file` hanya membuka file yang dibuat Jalantol sendiri. |
| Memeriksa setiap upload dengan checksum. | Menghapus backup di Drive saat file lokal kamu hapus. |
| Menyimpan **snapshot** per tanggal, jadi versi lama tetap bisa diambil. | Menyalin balik dari Drive ke folder asli secara otomatis. |
| Me-restore ke folder **baru**, tanpa pernah menimpa file yang ada. | Mengatur ulang password kunci enkripsi. Tidak ada "lupa password". |

Poin kedua di kolom kanan justru fitur penyelamat: kalau kamu tidak sengaja menghapus folder, atau ransomware mengacak file di laptop, **backup lama di Drive tidak ikut terhapus**. Kamu tinggal mengambil snapshot sebelum kejadian.

### 1.3 Yang perlu disiapkan

- Jalantol **0.8.1** atau lebih baru, sudah terpasang seperti di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
- **Google OAuth client** (file JSON *Desktop app*) dan login Google yang sudah berhasil, juga dari panduan itu (bagian 12.2).
- **Password manager**, misalnya Bitwarden, 1Password, KeePassXC, atau yang bawaan browser. Kita akan menyimpan beberapa kunci di sana.
- Satu media di luar laptop untuk recovery kit, misalnya flashdisk, harddisk eksternal, atau akun cloud lain.
- 30 menit waktu santai.

---

## 2. Peta kunci: siapa membuka apa

Ini bagian yang paling sering membingungkan, jadi kita bahas di awal. Jalantol memakai beberapa kunci, dan masing-masing punya tugas berbeda:

| Kunci | Gunanya | Siapa yang membuat | Simpan di |
| --- | --- | --- | --- |
| **OAuth client JSON** | Identitas "aplikasi Google" milikmu. Backup lama terikat ke project dan akun Google ini. | Kamu, di Google Cloud Console | Password manager atau folder pribadi, **di luar** folder yang di-backup |
| **Vault recovery code** | Membuka katalog dan login Google lokal kalau keyring Windows ter-reset. | Jalantol, dicetak **sekali** saat kunci vault dibuat | Password manager, plus kertas di tempat aman |
| **`JALANTOL_BACKUP_KEY`** | Mengenkripsi **isi file** sebelum dikirim ke Drive. Tanpa kunci ini, file terenkripsi tidak bisa dibuka. | Kamu, dengan `drive keygen` | Password manager, **bukan** di laptop yang sama saja |
| **`JALANTOL_RECOVERY_KEY`** | Mengenkripsi **recovery kit** (`.jtkit`). | Kamu, dengan `drive keygen` | Password manager, terpisah dari kit-nya |
| **Owner key** | Login ke dashboard browser. Berganti setiap kali agent dijalankan. | Jalantol, setiap start | Tidak perlu disimpan |

Dua hal yang wajib diingat:

> 🔑 **Kunci backup dan kunci recovery harus beda**, dan keduanya harus bisa kamu ambil **tanpa laptop ini**. Kalau semuanya hanya tersimpan di laptop yang hilang, backup terenkripsimu ikut hilang.

> 🧾 **Vault recovery code** dicetak di terminal saat kunci vault lokal pertama kali dibuat, biasanya saat `drive login` pertama. Bunyinya `Vault recovery code (shown once; store it offline)`. Kalau kamu melewatkannya, kode itu tidak akan ditampilkan lagi. Itulah alasan saya menyarankan login pertama lewat terminal, supaya kodenya terlihat jelas.

---

## 3. Langkah 1: Buat kunci backup dan kunci recovery

Buka PowerShell di folder Jalantol, lalu buat dua kunci acak:

```powershell
.\jalantol.exe drive keygen
.\jalantol.exe drive keygen
```

![Dua kali drive keygen menghasilkan dua kunci heksadesimal 64 karakter yang berbeda](images/2026-12-24-backup-google-drive-dan-restore/01-buat-kunci.png)

*Setiap `drive keygen` mencetak kunci acak 256-bit (64 karakter heksadesimal). Kunci di gambar hanya contoh. Jangan dipakai, buat milikmu sendiri.*

Simpan keduanya **sekarang juga** di password manager, dengan nama yang jelas:

- `Jalantol - JALANTOL_BACKUP_KEY (enkripsi file)`
- `Jalantol - JALANTOL_RECOVERY_KEY (recovery kit)`

`drive keygen` tidak menyentuh Google sama sekali. Ia hanya membuat angka acak, jadi aman dijalankan berkali-kali. Sebaliknya, **jangan** membuat kunci baru untuk backup yang sudah berjalan. Kunci yang dipakai sejak upload pertama harus tetap sama selamanya.

Penasaran perintah Drive apa saja yang ada? Jalankan `.\jalantol.exe drive --help`:

![Daftar perintah jalantol drive: unlock, identity, companion, login, keygen, recover, unpack, restore-kit, bundle, trigger, select, logout, run](images/2026-12-24-backup-google-drive-dan-restore/02-perintah-drive.png)

*Tiga perintah yang akan kita pakai di bagian pemulihan: `unpack`, `restore-kit`, dan `recover`. Ketiganya dijelaskan di bagian 10 dan 11.*

---

## 4. Langkah 2: Jalankan Jalantol dengan kunci di environment

Jalantol membaca kunci dari **variabel lingkungan** (*environment variable*), bukan dari file konfigurasi. Kuncinya tidak pernah ditulis ke disk oleh Jalantol, dan tidak diteruskan ke program lain yang dijalankan Jalantol (seperti PowerShell atau browser).

### 4.1 Cara yang saya sarankan: per jendela PowerShell

Kunci hanya hidup selama jendela PowerShell itu terbuka, tidak terlihat di layar, dan tidak tersimpan di riwayat perintah:

```powershell
$k = Read-Host "Backup key" -AsSecureString
$env:JALANTOL_BACKUP_KEY = [Net.NetworkCredential]::new('', $k).Password
$k = Read-Host "Recovery key" -AsSecureString
$env:JALANTOL_RECOVERY_KEY = [Net.NetworkCredential]::new('', $k).Password
Remove-Variable k
```

Tempel kunci dari password manager setiap kali diminta (yang muncul hanya bintang-bintang).

Lalu, dari **jendela yang sama**, jalankan Jalantol. Pilih salah satu:

**Aplikasi desktop:**

```powershell
.\jalantol-desktop.exe
```

Aplikasi desktop meneruskan kunci tadi ke agent backup yang dijalankannya. Di layar setup, buka **Encryption and paired devices** dan centang **Encrypt uploads with the configured backup key**.

**Atau lewat terminal:**

```powershell
.\jalantol.exe drive run "D:\Dokumen Penting" --device pc-rumah --restore-dir "D:\Jalantol-Restores" --encrypt
```

Kalau kamu lupa mengisi `JALANTOL_BACKUP_KEY`, agent menolak berjalan dengan pesan `--encrypt requires JALANTOL_BACKUP_KEY`. Itu disengaja: lebih baik gagal di awal daripada diam-diam meng-upload tanpa enkripsi.

### 4.2 Kalau ingin backup jalan otomatis saat login Windows

Fitur **Launch Jalantol when I sign in** menjalankan Jalantol tanpa jendela PowerShell, jadi kuncinya harus tersedia di environment akun Windows-mu:

```powershell
[Environment]::SetEnvironmentVariable("JALANTOL_BACKUP_KEY", "<tempel kunci backup>", "User")
[Environment]::SetEnvironmentVariable("JALANTOL_RECOVERY_KEY", "<tempel kunci recovery>", "User")
```

Setelah itu, keluar lalu login ulang ke Windows supaya variabelnya terbaca.

> ⚖️ **Pertimbangkan dulu.** Cara ini menyimpan kunci sebagai teks biasa di profil Windows-mu, dan bisa dibaca program apa pun yang berjalan di akunmu. Ini kompromi antara kenyamanan dan keamanan. Untuk laptop pribadi yang terenkripsi BitLocker dan selalu dikunci saat ditinggal, banyak orang menerimanya. Yang penting: **kunci tetap harus ada di password manager**, karena laptop ini bisa hilang.

### 4.3 Dua aturan emas enkripsi

1. **Aktifkan `--encrypt` sejak upload pertama**, lalu jangan diubah. Mengganti mode enkripsi, akun Google, atau folder sumber membutuhkan katalog perangkat baru dengan nama perangkat lain.
2. **Enkripsi melindungi isi file**, bukan semuanya. Nama file, ukuran, struktur folder, dan waktu upload tetap terlihat di Drive. Kalau nama file pun rahasia, beri nama netral atau bungkus dulu dalam arsip terenkripsi.

---

## 5. Langkah 3: Backup pertama yang terenkripsi

Di dashboard, klik **New upload**, pilih **Entire approved folder**, biarkan **When** di **Now**, lalu klik **Preview**:

![Jendela New upload dengan ringkasan preview: 11 file, 19,96 MB, tujuan My Drive / Jalantol / studio / Archive, dan daftar file](images/2026-12-24-backup-google-drive-dan-restore/03-preview-backup-terenkripsi.png)

*Preview sebelum upload. Periksa jumlah file, total ukuran, dan tujuannya. Di contoh ini perangkatnya bernama `studio` dan tujuannya `Archive`.*

Klik **Queue upload**. Tunggu sampai statusnya **Queue complete**:

![Dashboard Drive uploads dengan status Queue complete dan antrean kosong](images/2026-12-24-backup-google-drive-dan-restore/04-backup-pertama-selesai.png)

*Backup pertama selesai. Di panel kanan, **Source devices** menampilkan **Encryption on**, tanda bahwa kunci backup terbaca dan dipakai.*

Setiap upload yang selesai mencatat satu **snapshot**: daftar lengkap file pada saat itu. Snapshot inilah yang nanti kita pakai untuk restore.

---

## 6. Langkah 4: Jadwal otomatis setiap malam

Backup yang harus diingat-ingat akan terlupa. Buka menu **Schedules → New schedule**:

![Form New schedule: perangkat studio, Entire approved folder, tujuan Archive, When diisi Every day jam 02:00](images/2026-12-24-backup-google-drive-dan-restore/05-jadwal-baru.png)

*Pilihan **When**: **Watch for changes** (backup setiap ada perubahan), **Every day**, atau **Sundays**, dengan jam lokal perangkat sumber. Kotak di bawahnya mengingatkan bahwa upload jadwal ini terenkripsi.*

Untuk pemula saya sarankan **Every day** jam **02:00**, saat laptop biasanya tidak dipakai. Klik **Preview**, periksa ringkasannya, lalu simpan:

![Daftar Scheduled folders berisi Entire source, studio, Archive, daily@02:00, dengan jadwal berikutnya besok jam 2 pagi](images/2026-12-24-backup-google-drive-dan-restore/06-jadwal-tersimpan.png)

*Jadwal tersimpan. Terlihat kapan backup berikutnya berjalan. **Run now** menjalankannya saat itu juga.*

Beberapa hal yang perlu diketahui:

- Jadwal hanya berjalan kalau **agent Jalantol menyala** dan komputernya tidak tidur. Kalau laptop mati jam 2 pagi, backup berjalan di putaran berikutnya.
- **Watch for changes** cocok untuk folder yang sering berubah, misalnya folder kerja. Jalantol hanya meng-upload file yang berubah. Lewat **Upload settings** kamu bisa mengatur agar file yang baru saja ditulis ditunggu dulu sebelum di-upload.
- File yang tidak berubah **tidak di-upload ulang**. Snapshot baru memakai ulang salinan yang sudah ada di Drive.

---

## 7. Langkah 5: Buktikan backup-nya bisa dipulihkan

Ini inti artikel ini. Buka menu **Recovery**:

![Recovery: Backup health 11 verified, peringatan kuning Never proven run a test restore, dan tombol Reconnect, Check Drive copies, Verify contents, Export recovery kit](images/2026-12-24-backup-google-drive-dan-restore/07-recovery-belum-terbukti.png)

*Perhatikan tulisan kuning **Never proven · run a test restore**. Jalantol jujur: upload memang sudah terverifikasi, tapi belum pernah ada restore sungguhan yang membuktikan semuanya bisa dikembalikan.*

Ada tiga tingkat pemeriksaan, dari yang paling ringan:

| Tombol | Yang dicek | Biaya |
| --- | --- | --- |
| **Check Drive copies** | Metadata setiap versi di Drive: ukuran, lokasi, checksum. Tidak mengunduh isi. | Ringan, tapi satu permintaan API per versi |
| **Verify contents** | Mengunduh sebagian objek, mendekripsi kalau terenkripsi, dan memeriksa checksum-nya, tanpa menyimpan hasilnya. Setiap klik melanjutkan ke objek berikutnya. | Memakai kuota internet sebesar objek yang dicek |
| **Test restore** | Me-restore **satu file kecil** dari ujung ke ujung: unduh, dekripsi, cek checksum, lalu tulis ke folder restore. | Kecil, cukup satu file |

**Test restore** adalah yang menghapus tulisan kuning tadi. Klik, lalu konfirmasi:

![Dialog Test restore: Restore one small backed-up file end to end: download, decrypt, check its checksum and write it to the restore folder](images/2026-12-24-backup-google-drive-dan-restore/13-test-restore-konfirmasi.png)

*Konfirmasi Test restore. Jalantol memilih satu file kecil yang sudah terverifikasi secara acak.*

Beberapa detik kemudian, **Backup health** berubah:

![Backup health kini menampilkan Last proven restore: just now beserta nama file yang di-restore](images/2026-12-24-backup-google-drive-dan-restore/14-recovery-terbukti.png)

*Sekarang tertulis **Last proven restore: just now** beserta nama filenya. Bukti nyata bahwa jalur unduh, dekripsi, dan tulis berfungsi dengan kunci yang kamu pakai.*

> 🆕 **Tombol Test restore hadir mulai Jalantol 0.8.2.** Di 0.8.1, tulisan *Never proven* baru terisi oleh pemeriksaan bulanan otomatis. Aktifkan lewat ikon **Upload settings** (gerigi di kanan atas) dengan mencentang **Verify a random backup each month**. Setelah itu, sebulan sekali Jalantol me-restore satu file kecil secara acak dan mencatat hasilnya di tempat yang sama.

Setelah tes otomatis lulus, **buka sendiri file hasil restore-nya** di folder restore. Mesin bisa memeriksa checksum, tapi hanya kamu yang tahu apakah PDF itu memang dokumen yang benar.

---

## 8. Langkah 6: Restore folder dari snapshot lama

Skenario sehari-hari: seminggu setelah backup pertama, kamu mengubah satu spreadsheet, menambah dua file, dan **menghapus `Laporan-Q3.docx`**. Lalu kamu sadar laporan itu masih dibutuhkan.

Buka menu **Backups**:

![Menu Backups dengan dua snapshot: #2 dan #1, masing-masing dengan tombol Restore folder dan Compare](images/2026-12-24-backup-google-drive-dan-restore/08-daftar-snapshot.png)

*Setiap baris adalah satu snapshot: nomor, perangkat, jumlah file, dan tujuan. Snapshot terbaru ada di atas.*

### 8.1 Bandingkan dulu

Klik **Compare** pada snapshot lama (#1), pilih snapshot pembanding, lalu klik **Compare**:

![Dialog Compare snapshots: Added natal-01.jpg, Changed Anggaran-2027.xlsx, Removed Laporan-Q3.docx, Added Proposal-Klien-Baru.docx](images/2026-12-24-backup-google-drive-dan-restore/09-bandingkan-snapshot.png)

*Perbedaan dari snapshot #1 ke #2: satu foto dan satu proposal ditambahkan, satu spreadsheet berubah, dan **Laporan-Q3.docx dihapus**. Sekarang kita tahu snapshot mana yang masih menyimpannya.*

### 8.2 Restore

Tutup dialognya. Pada snapshot **#1**, klik **Restore folder**:

![Dialog Restore folder: Download verified copies into a new restore directory, dengan pilihan Destination studio](images/2026-12-24-backup-google-drive-dan-restore/10-restore-folder.png)

*Pilih perangkat tujuan. Untuk backup terenkripsi, perangkat tujuan harus memakai kunci backup yang sama.*

Klik **Restore**. Progresnya bisa dipantau di **Activity log**:

![Activity log: studio restore, Restored 11 files to studio / restore-…](images/2026-12-24-backup-google-drive-dan-restore/11-activity-restore-selesai.png)

*`Restored 11 files`: seluruh isi snapshot #1 sudah diunduh, didekripsi, dan dicek checksum-nya.*

Hasilnya masuk ke folder **baru** di dalam folder restore. Folder asli tidak disentuh sama sekali:

![PowerShell Get-ChildItem di D:\Jalantol-Restores: folder restore-… berisi 11 file termasuk Kerja\Laporan-Q3.docx, plus satu folder hasil Test restore dan file recovery kit](images/2026-12-24-backup-google-drive-dan-restore/12-isi-folder-restore.png)

*Isi folder restore. `Kerja\Laporan-Q3.docx` kembali. Folder bernama `restore-<angka>-…` yang hanya berisi satu file adalah hasil Test restore, dan file `.jtkit` adalah recovery kit dari langkah berikutnya.*

Salin file yang kamu butuhkan dari folder restore ke tempat aslinya. Jalantol sengaja tidak melakukannya otomatis: **restore tidak pernah menimpa file yang ada**, jadi tidak ada risiko versi lama menimpa pekerjaan terbarumu.

Untuk satu file saja, kamu tidak perlu me-restore seluruh snapshot. Buka **Drive history**, cari filenya, lalu klik **Restore** pada versi yang diinginkan.

---

## 9. Langkah 7: Ekspor recovery kit

Semua yang kita lakukan sejauh ini bergantung pada **katalog lokal**: database terenkripsi di laptop yang mencatat file mana tersimpan di objek Drive mana. Kalau laptopnya hilang, katalognya ikut hilang.

**Recovery kit** adalah salinan portabel dari katalog itu, terenkripsi dengan `JALANTOL_RECOVERY_KEY`.

| Isi recovery kit | **Tidak** berisi |
| --- | --- |
| Daftar versi, snapshot, checksum, dan ID file Drive | Isi file |
|  | Login Google (OAuth) |
|  | Sesi upload yang sedang berjalan |
|  | Kunci rahasia apa pun |

Jadi kit ini kecil dan aman dicadangkan di mana saja, asal kunci recovery-nya disimpan **terpisah**.

Di menu **Recovery**, klik **Export recovery kit**:

![Dialog Export recovery kit: Write an encrypted catalog to the restore folder on this device. Keep your keys separately](images/2026-12-24-backup-google-drive-dan-restore/15-ekspor-recovery-kit.png)

*Di komputer sungguhan, Windows akan meminta konfirmasi dengan Windows Hello atau PIN sebelum kit ditulis. Ini salah satu tindakan yang dilindungi otorisasi sistem operasi.*

Setelah dikonfirmasi, nama file kit muncul di bagian bawah layar:

![Notifikasi jalantol-studio-1798120011.jtkit setelah ekspor](images/2026-12-24-backup-google-drive-dan-restore/16-recovery-kit-tersimpan.png)

*Kit ditulis ke folder restore dengan nama `jalantol-<perangkat>-<waktu>.jtkit`.*

Sekarang yang terpenting: **pindahkan kit itu keluar dari laptop**, misalnya ke flashdisk, harddisk eksternal, atau cloud lain. Kit yang hanya ada di laptop yang hilang tidak ada gunanya.

Kapan perlu ekspor ulang?

- Setelah backup penting, misalnya akhir bulan.
- Setelah **Repair damaged versions**, karena kit lama merujuk ke ID file Drive yang lama.
- Sebelum meng-update Jalantol ke versi baru.

### 9.1 Pastikan kit-nya bisa dibuka

Kit yang belum pernah dibuka sama nilainya dengan backup yang belum pernah di-restore. Untungnya, membuka kit bisa dilakukan **offline**, tanpa Google sama sekali:

```powershell
# Isi $env:JALANTOL_RECOVERY_KEY dulu seperti di bagian 4.1
.\jalantol.exe drive unpack .\jalantol-studio-1798120011.jtkit .\inventory.jsonl
```

![drive unpack membuka kit menjadi inventory.jsonl berisi 40 baris, lalu daftar snapshot 1 dan 2](images/2026-12-24-backup-google-drive-dan-restore/17-buka-kit-offline.png)

*`drive unpack` berhasil membuka kit dengan kunci recovery. Isinya 40 baris JSON, dan perintah terakhir menampilkan nomor snapshot yang tercatat di dalamnya: 1 dan 2, sama dengan yang terlihat di menu Backups.*

Kalau kuncinya salah atau kit-nya rusak, `unpack` gagal dan tidak menulis apa pun. `unpack` juga tidak pernah menimpa file yang sudah ada.

> ⚠️ File `inventory.jsonl` hasil `unpack` **tidak terenkripsi**. Isinya nama file, ukuran, checksum, dan ID Drive. Hapus setelah selesai mengecek, atau simpan di tempat yang sama amannya dengan dokumen pribadimu.

---

## 10. Skenario A: laptop hilang, pulihkan di laptop baru

Hari buruk itu datang. Laptop lama hilang, dan kamu punya laptop baru. Inilah saatnya semua persiapan tadi terbayar.

**Yang kamu butuhkan:**

- Akun Google yang sama, dan **OAuth client JSON yang sama** (project Google Cloud yang sama).
- `JALANTOL_RECOVERY_KEY` dan `JALANTOL_BACKUP_KEY` dari password manager.
- File `.jtkit` dari flashdisk atau cloud.

**Langkah-langkahnya:**

1. Pasang Jalantol di laptop baru seperti di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
2. Login ke Google dengan client JSON yang sama:

   ```powershell
   .\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.apps.googleusercontent.com.json"
   ```

   Akun Google yang berbeda akan ditolak saat restore, karena objek di Drive terikat ke akun pemiliknya.

3. Isi kedua kunci di jendela PowerShell yang sama (bagian 4.1).
4. Lihat isi kit dan pilih snapshot-nya (bagian 9.1), lalu restore ke folder **baru**:

   ```powershell
   .\jalantol.exe drive restore-kit D:\Arsip-Aman\jalantol-studio-1798120011.jtkit D:\Pulihan --snapshot 2
   ```

   Atau satu versi file saja. Nomor versinya adalah kolom `id` di baris `inventory.jsonl` yang berisi `job` dengan path file tersebut:

   ```powershell
   .\jalantol.exe drive restore-kit D:\Arsip-Aman\jalantol-studio-1798120011.jtkit D:\Pulihan-Satu-File --version 7
   ```

![Bantuan drive restore-kit: Restore a snapshot or version directly from a portable recovery kit into a new directory, dengan opsi --snapshot dan --version](images/2026-12-24-backup-google-drive-dan-restore/18-bantuan-restore-kit.png)

*`restore-kit` mengunduh langsung dari Drive berdasarkan isi kit, ke direktori baru. Pilih `--snapshot` untuk satu folder utuh, atau `--version` untuk satu versi file.*

5. Buka beberapa file hasil pemulihan dan pastikan semuanya utuh.
6. Untuk melanjutkan backup dari laptop baru, mulailah dengan **nama perangkat baru**, misalnya `laptop-baru`, dan backup pertama yang baru. Catalog lama tetap bisa kamu pulihkan dari kit kapan saja.

---

## 11. Skenario B: katalog dan recovery kit ikut hilang

Skenario terburuk: laptop hilang **dan** kamu belum pernah mengekspor recovery kit. Apakah datanya hilang?

**Kalau backup-nya tidak terenkripsi**, tidak. Buka Google Drive di browser, masuk ke folder **Jalantol / *nama-perangkat* / *tujuan***, lalu unduh file-filenya seperti biasa.

**Kalau backup-nya terenkripsi**, masih bisa, tapi satu per satu:

1. Di Google Drive (web), buka file `.jtenc` yang ingin dipulihkan, lalu unduh.
2. Catat **ID file Drive**-nya dari alamat di browser. Bentuknya `https://drive.google.com/file/d/<ID>/view`, dan bagian `<ID>` itulah yang dibutuhkan.
3. Isi `$env:JALANTOL_BACKUP_KEY`, lalu:

   ```powershell
   .\jalantol.exe drive recover --drive-id <ID> .\Laporan-Q3.docx.jtenc .\Laporan-Q3.docx
   ```

![Bantuan drive recover: Decrypt a downloaded .jtenc file even if the local catalog was lost, dengan --drive-id](images/2026-12-24-backup-google-drive-dan-restore/19-bantuan-recover.png)

*`drive recover` tidak butuh katalog, kit, maupun login Google. Cukup file `.jtenc`, ID Drive aslinya, dan kunci backup.*

Kenapa ID Drive diperlukan? Setiap potongan terenkripsi "terkunci" ke ID file aslinya, sehingga file tidak bisa ditukar diam-diam. Akibatnya, **salinan** file yang kamu buat di Drive punya ID baru dan tidak bisa dipakai. Selalu gunakan file aslinya.

Pelajarannya jelas: **ekspor recovery kit**. Dengan kit, ribuan file kembali dengan satu perintah. Tanpa kit, kamu memulihkannya satu per satu.

---

## 12. Checklist bulanan 10 menit

Simpan daftar ini di kalender, misalnya setiap tanggal 1:

- [ ] **Recovery → Backup health**: jumlah *flagged versions* `0`, dan *Last proven restore* belum lewat sebulan.
- [ ] Klik **Test restore**, lalu buka file hasilnya.
- [ ] Klik **Verify contents** satu kali.
- [ ] **Backups**: snapshot terbaru bertanggal kemarin atau hari ini (kalau jadwal harian).
- [ ] **Export recovery kit**, pindahkan ke flashdisk atau cloud lain, lalu hapus kit lama yang sudah tidak perlu.
- [ ] Pastikan kunci backup dan recovery masih bisa kamu buka di password manager **dari perangkat lain**.
- [ ] Setahun sekali: latihan Skenario A di komputer lain, dengan folder uji kecil.

---

## 13. Troubleshooting dan FAQ

| Masalah | Penyebab dan solusi |
| --- | --- |
| `--encrypt requires JALANTOL_BACKUP_KEY` | Agent dijalankan dengan enkripsi, tapi kunci belum ada di environment. Isi kuncinya (bagian 4) di jendela yang sama, lalu jalankan ulang. |
| `Set JALANTOL_RECOVERY_KEY on the source and restart the agent` saat ekspor kit | Agent sumber belum punya kunci recovery. Isi variabelnya, lalu hentikan dan jalankan ulang agent. |
| `No verified file to restore yet` saat Test restore | Belum ada upload yang selesai dan terverifikasi. Jalankan backup dulu. |
| Backup tiba-tiba berhenti dan diminta login ulang | Untuk aplikasi Google berstatus *Testing*, Google membatasi login sekitar tujuh hari. Jalankan `drive login` lagi, lalu **Recovery → Reconnect**. |
| `sign into the original Google account` saat `restore-kit` | Kamu login dengan akun Google lain. Backup terikat ke akun aslinya. Jalankan `drive logout`, lalu `drive login` dengan akun yang benar. |
| `catalog mismatch. Keep the same account, source, encryption mode and backup key or choose a new device name` | Akun, folder sumber, mode enkripsi, atau kunci backup berbeda dari yang dipakai sejak awal untuk nama perangkat ini. Kembalikan pengaturan aslinya, atau mulai dengan nama perangkat baru. |
| `choose a new output folder` | `restore-kit` hanya menulis ke folder yang belum ada. Pilih nama folder baru. |
| Ada versi yang ditandai di **Review** | File berubah saat di-upload, atau salinan di Drive diubah, dipindah, atau dibuang. Periksa daftarnya. **Check Drive copies** memeriksa semua versi. |

**Apakah Google bisa membaca file terenkripsi saya?** Tidak bisa membaca isinya. Isi file dienkripsi dengan XChaCha20-Poly1305 di komputermu sebelum dikirim. Google tetap melihat nama file, ukuran, dan struktur folder.

**Kalau kunci backup hilang, bisakah tim Jalantol membantu?** Tidak. Tidak ada pintu belakang dan tidak ada reset. Itulah sebabnya bagian 2 dan 3 sangat menekankan password manager.

**Bolehkah satu kunci backup dipakai di beberapa komputer?** Boleh, misalnya supaya komputer lain bisa me-restore backup terenkripsi milik komputer pertama. Yang penting setiap komputer punya **nama perangkat** sendiri yang unik dan stabil.

**Apakah menghapus file di laptop ikut menghapusnya di Drive?** Tidak. Versi lama tetap ada di Drive dan di snapshot. Membersihkan riwayat lama hanya bisa dilakukan lewat **Storage → Review history** dan **Review Drive Trash**, masing-masing dengan pratinjau dan konfirmasi.

---

## 14. Contekan

```powershell
# 1. Buat kunci (sekali), lalu simpan di password manager
.\jalantol.exe drive keygen    # -> JALANTOL_BACKUP_KEY
.\jalantol.exe drive keygen    # -> JALANTOL_RECOVERY_KEY

# 2. Isi kunci untuk jendela ini saja
$k = Read-Host "Backup key" -AsSecureString
$env:JALANTOL_BACKUP_KEY = [Net.NetworkCredential]::new('', $k).Password
$k = Read-Host "Recovery key" -AsSecureString
$env:JALANTOL_RECOVERY_KEY = [Net.NetworkCredential]::new('', $k).Password
Remove-Variable k

# 3. Jalankan backup terenkripsi (atau .\jalantol-desktop.exe dan centang enkripsi)
.\jalantol.exe drive run "D:\Dokumen Penting" --device pc-rumah --restore-dir "D:\Jalantol-Restores" --encrypt

# 4. Buka recovery kit secara offline untuk memastikan kit-nya sehat
.\jalantol.exe drive unpack .\jalantol-pc-rumah-XXXXXXXXXX.jtkit .\inventory.jsonl

# 5. Laptop hilang: pulihkan satu snapshot di laptop baru
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive restore-kit .\jalantol-pc-rumah-XXXXXXXXXX.jtkit D:\Pulihan --snapshot 2

# 6. Tanpa katalog dan kit: pulihkan satu file .jtenc dari Drive
.\jalantol.exe drive recover --drive-id <ID> .\file.jtenc .\file-asli
```

---

Backup yang baik bukan yang paling canggih, tapi yang **sudah pernah kamu coba pulihkan**. Luangkan 30 menit hari ini untuk kunci, jadwal, dan satu uji restore, lalu 10 menit setiap bulan. Kalau suatu hari laptopmu hilang, kamu akan berterima kasih pada dirimu sendiri. Kalau ada langkah yang membingungkan, kabari kami supaya panduan ini bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.1. Tombol **Test restore** baru tersedia mulai 0.8.2. Screenshot dashboard diambil dari dashboard asli Jalantol (agent, katalog terenkripsi, dan halaman web yang sama) yang dijalankan di lingkungan uji repository dengan **server Google Drive simulasi**. Karena itu, angka kapasitas seperti "6.42 TB of 20 TB", nama perangkat `studio`, dan isi folder adalah data demo, bukan akun sungguhan. Semua langkah benar-benar dijalankan: upload, jadwal, snapshot, compare, restore folder, test restore, verifikasi, dan ekspor kit. Screenshot PowerShell berisi output asli build rilis Windows 0.8.1, termasuk `drive keygen` dan `drive unpack` pada kit hasil ekspor tadi. Kunci di gambar hanya kunci demo. Di screenshot, folder kerja ditampilkan sebagai `D:\Jalantol-Restores` dan `D:\Arsip-Aman`. Di komputer sungguhan, ekspor kit dan beberapa tindakan lain meminta konfirmasi Windows Hello, yang tidak muncul di lingkungan uji. `drive restore-kit` dan `drive recover` hanya ditampilkan bantuannya karena keduanya membutuhkan akun Google dan file Drive sungguhan.*
