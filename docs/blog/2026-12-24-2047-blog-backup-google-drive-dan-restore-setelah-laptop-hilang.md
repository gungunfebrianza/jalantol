---
title: "Backup ke Google Drive yang Benar-Benar Bisa Dipulihkan: Enkripsi, Jadwal, Uji Restore, dan Recovery Kit"
date: 2026-12-24 20:47
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (fitur terbaru pasca-0.8.2 ditandai 🆕)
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

> 🆕 **Diperbarui untuk Jalantol 0.8.6.** Semua langkah utama dari 0.8.2 (tombol **Test restore**, `drive keys`, **Keep a recovery kit on Drive**, wizard restore desktop, dan `drive restore-drive`) tetap berlaku, ditambah pengaman baru sejak 0.8.5–0.8.6: **Ransomware Guard** otomatis, `--timeline` & `--compare` di `restore-drive` (termasuk format waktu lokal di `--before`), monitoring headless `drive status --check --max-age --json`, penjelasan token OAuth 7 hari, serta indikator alert di ikon tray.

---

## Daftar isi

1. [Prinsip dasar sebelum mulai](#1-prinsip-dasar-sebelum-mulai)
2. [Peta kunci: siapa membuka apa](#2-peta-kunci-siapa-membuka-apa)
3. [Langkah 1: Buat kunci backup dan kunci recovery](#3-langkah-1-buat-kunci-backup-dan-kunci-recovery)
4. [Langkah 2: Simpan kunci supaya Jalantol bisa memakainya](#4-langkah-2-simpan-kunci-supaya-jalantol-bisa-memakainya)
5. [Langkah 3: Backup pertama yang terenkripsi](#5-langkah-3-backup-pertama-yang-terenkripsi)
6. [Langkah 4: Jadwal otomatis setiap malam](#6-langkah-4-jadwal-otomatis-setiap-malam)
7. [Langkah 5: Buktikan backup-nya bisa dipulihkan](#7-langkah-5-buktikan-backup-nya-bisa-dipulihkan)
8. [Langkah 6: Restore folder dari snapshot lama](#8-langkah-6-restore-folder-dari-snapshot-lama)
9. [Langkah 7: Ekspor recovery kit](#9-langkah-7-ekspor-recovery-kit)
10. [Skenario A: laptop hilang, pulihkan di laptop baru](#10-skenario-a-laptop-hilang-pulihkan-di-laptop-baru)
11. [Skenario B: recovery kit pun tidak ada](#11-skenario-b-recovery-kit-pun-tidak-ada)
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

- Jalantol **0.8.6** (atau minimal 0.8.5 untuk fitur Ransomware Guard & `--timeline`), sudah terpasang seperti di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
- **Google OAuth client** (file JSON *Desktop app*) dan login Google yang sudah berhasil, juga dari panduan itu (bagian 12.2).
- **Password manager**, misalnya Bitwarden, 1Password, KeePassXC, atau yang bawaan browser. Kita akan menyimpan beberapa kunci di sana.
- Satu media di luar laptop untuk recovery kit, misalnya flashdisk, harddisk eksternal, atau akun cloud lain.
- 30 menit waktu santai.

---

## 2. Peta kunci: siapa membuka apa

Ini bagian yang paling sering membingungkan, jadi kita bahas di awal. Visualisasi hubungan antar kunci:

```mermaid
flowchart LR
    OAUTH["OAuth Client JSON<br/>(Google Cloud Console)"] --> DRIVE["Akun Google Drive<br/>My Drive / Jalantol"]
    VAULT["Vault Recovery Code<br/>(buka ulang keyring lokal)"] --> CAT["Katalog & Token Lokal<br/>catalog.jtdb + oauth.bin"]
    BKEY["JALANTOL_BACKUP_KEY<br/>(enkripsi isi file)"] --> ENC["Objek .jtenc di Drive"]
    RKEY["JALANTOL_RECOVERY_KEY<br/>(enkripsi katalog portabel)"] --> KIT["Recovery Kit (.jtkit)"]
    KIT -. "Peta ID Drive + Snapshot" .-> ENC
```

Jalantol memakai beberapa kunci, dan masing-masing punya tugas berbeda:

| Kunci | Gunanya | Siapa yang membuat | Simpan di |
| --- | --- | --- | --- |
| **OAuth client JSON** | Identitas "aplikasi Google" milikmu. Backup lama terikat ke project dan akun Google ini. | Kamu, di Google Cloud Console | Password manager atau folder pribadi, **di luar** folder yang di-backup |
| **Vault recovery code** | Membuka katalog dan login Google lokal kalau keyring Windows ter-reset. | Jalantol, dicetak **sekali** saat kunci vault dibuat | Password manager, plus kertas di tempat aman |
| **`JALANTOL_BACKUP_KEY`** | Mengenkripsi **isi file** sebelum dikirim ke Drive. Tanpa kunci ini, file terenkripsi tidak bisa dibuka. | Kamu, dengan `drive keygen` | Password manager, **bukan** di laptop yang sama saja |
| **`JALANTOL_RECOVERY_KEY`** | Mengenkripsi **recovery kit** (`.jtkit`). | Kamu, dengan `drive keygen` | Password manager, terpisah dari kit-nya |
| **Owner key** | Login ke dashboard browser. Berganti setiap kali agent dijalankan. | Jalantol, setiap start | Tidak perlu disimpan |

Dua hal yang wajib diingat:

> 🔑 **Kunci backup dan kunci recovery harus beda**, dan keduanya harus bisa kamu ambil **tanpa laptop ini**. Kalau semuanya hanya tersimpan di laptop yang hilang, backup terenkripsimu ikut hilang.

> 🧾 **Vault recovery code** dibuat bersama kunci vault lokal, biasanya saat login Google pertama. Lewat terminal, kodenya dicetak sekali dengan tulisan `Vault recovery code (shown once; store it offline)`.

🆕 Di aplikasi desktop 0.8.2, kodenya langsung muncul setelah kamu menghubungkan Google untuk pertama kali:

![Aplikasi desktop: kotak Write down your vault recovery code berisi kode heksadesimal berkelompok, dengan tombol Show code dan I wrote it down](images/2026-12-24-backup-google-drive-dan-restore/01-desktop-kode-recovery.png)

*Tulis kodenya di password manager, lalu klik **I wrote it down**. Kode di gambar hanya contoh.*

Terlewat? Tidak masalah lagi. Kodenya bisa ditampilkan ulang setelah konfirmasi Windows Hello: di aplikasi desktop lewat **Connection diagnostics → Show vault recovery code**, atau di terminal:

```powershell
.\jalantol.exe drive unlock --show-recovery-code
```

(Di 0.8.1 kode ini hanya tampil sekali, saat `drive login` pertama di terminal.)

---

## 3. Langkah 1: Buat kunci backup dan kunci recovery

Buka PowerShell di folder Jalantol, lalu buat dua kunci acak:

```powershell
.\jalantol.exe drive keygen
.\jalantol.exe drive keygen
```

![Dua kali drive keygen menghasilkan dua kunci heksadesimal 64 karakter yang berbeda](images/2026-12-24-backup-google-drive-dan-restore/02-buat-kunci.png)

*Setiap `drive keygen` mencetak kunci acak 256-bit (64 karakter heksadesimal). Kunci di gambar hanya contoh. Jangan dipakai, buat milikmu sendiri.*

Simpan keduanya **sekarang juga** di password manager, dengan nama yang jelas:

- `Jalantol - JALANTOL_BACKUP_KEY (enkripsi file)`
- `Jalantol - JALANTOL_RECOVERY_KEY (recovery kit)`

`drive keygen` tidak menyentuh Google sama sekali. Ia hanya membuat angka acak, jadi aman dijalankan berkali-kali. Sebaliknya, **jangan** membuat kunci baru untuk backup yang sudah berjalan. Kunci yang dipakai sejak upload pertama harus tetap sama selamanya.

Penasaran perintah Drive apa saja yang ada? Jalankan `.\jalantol.exe drive --help`:

![Daftar perintah jalantol drive: unlock, identity, companion, login, keygen, keys, recover, unpack, restore-kit, restore-drive, bundle, trigger, select, logout, run](images/2026-12-24-backup-google-drive-dan-restore/03-perintah-drive.png)

*`keys` menyimpan kunci di komputer ini (bagian 4). `unpack`, `restore-kit`, `restore-drive`, dan `recover` adalah perintah pemulihan, dijelaskan di bagian 9 sampai 11.*

---

## 4. Langkah 2: Simpan kunci supaya Jalantol bisa memakainya

Password manager adalah tempat **cadangan** kuncinya. Tapi Jalantol juga butuh kunci itu di komputer ini, setiap kali backup berjalan, termasuk backup terjadwal jam 2 pagi saat kamu tidur.

### 4.1 🆕 Cara yang saya sarankan: simpan di vault komputer ini

Mulai 0.8.2, Jalantol bisa menyimpan kunci di **vault** yang sama dengan katalognya: terenkripsi, terkunci ke akun Windows-mu, dan dibuka lewat Windows Hello saat disimpan. Kuncinya tidak pernah ditulis sebagai teks biasa.

**Di aplikasi desktop**, buka **Encryption and paired devices**, tempel kunci di **Backup key**, klik **Store**, lalu lakukan hal yang sama di **Recovery key**:

![Aplikasi desktop: bagian Encryption and paired devices dengan status Backup key not set, Recovery key not set, serta kolom Backup key dan Recovery key masing-masing dengan tombol Store](images/2026-12-24-backup-google-drive-dan-restore/05-desktop-simpan-kunci.png)

*Baris kecil di atas kolom menunjukkan status kunci. Setelah disimpan, kolomnya dikosongkan lagi dan statusnya berubah menjadi `stored on this computer`.*

**Atau lewat terminal.** Kuncinya diketik di prompt tersembunyi, jadi tidak muncul di layar maupun di riwayat perintah:

```powershell
.\jalantol.exe drive keys set backup
.\jalantol.exe drive keys set recovery
.\jalantol.exe drive keys status
```

![Bantuan drive keys: perintah set, forget, dan status](images/2026-12-24-backup-google-drive-dan-restore/04-bantuan-keys.png)

*`keys status` menampilkan kunci mana yang tersimpan dan **sidik jari** pendeknya (12 karakter pertama hash kunci), tanpa pernah menampilkan kuncinya. Cocokkan sidik jari itu antar komputer untuk memastikan kuncinya sama.*

Setelah itu, centang **Encrypt uploads with the configured backup key** di aplikasi desktop, atau jalankan agent lewat terminal:

```powershell
.\jalantol.exe drive run "D:\Dokumen Penting" --device pc-rumah --restore-dir "D:\Jalantol-Restores" --encrypt
```

Kalau kunci backup belum ada, agent menolak berjalan dengan pesan `--encrypt requires JALANTOL_BACKUP_KEY (or run jalantol drive keys set backup)`. Itu disengaja: lebih baik gagal di awal daripada diam-diam meng-upload tanpa enkripsi.

Dua pengaman yang perlu kamu tahu:

- Kalau komputer ini sudah menyimpan kunci backup **lain**, `keys set backup` menolak menimpanya. Backup lama hanya bisa dibuka dengan kunci lamanya. Tambahkan `--replace` hanya kalau kamu benar-benar yakin.
- Kunci yang tersimpan tetap **wajib** ada di password manager. Vault ikut hilang bersama laptopnya.

Karena kuncinya ada di vault, **Launch Jalantol when I sign in** dan backup terjadwal langsung bisa berjalan tanpa jendela PowerShell.

### 4.2 Alternatif: kunci di environment, per jendela PowerShell

Kalau tidak mau menyimpan kunci di komputer sama sekali, isi kunci di environment. Kunci hanya hidup selama jendela PowerShell itu terbuka, dan selalu didahulukan dibanding kunci yang tersimpan:

```powershell
$k = Read-Host "Backup key" -AsSecureString
$env:JALANTOL_BACKUP_KEY = [Net.NetworkCredential]::new('', $k).Password
$k = Read-Host "Recovery key" -AsSecureString
$env:JALANTOL_RECOVERY_KEY = [Net.NetworkCredential]::new('', $k).Password
Remove-Variable k
```

Lalu jalankan `.\jalantol-desktop.exe` atau `drive run` dari **jendela yang sama**. Konsekuensinya, backup terjadwal hanya berjalan selama jendela itu terbuka.

> ⚖️ Di 0.8.1 belum ada `drive keys`. Untuk backup otomatis saat login, satu-satunya cara adalah menyimpan kunci sebagai variabel environment akun Windows dengan `[Environment]::SetEnvironmentVariable("JALANTOL_BACKUP_KEY", "<kunci>", "User")`. Kuncinya tersimpan sebagai teks biasa dan bisa dibaca program apa pun di akunmu. Setelah update ke 0.8.2, pindahkan ke `drive keys set`, lalu hapus variabel itu.

### 4.3 Dua aturan emas enkripsi

1. **Aktifkan `--encrypt` sejak upload pertama**, lalu jangan diubah. Mengganti mode enkripsi, akun Google, atau folder sumber membutuhkan katalog perangkat baru dengan nama perangkat lain.
2. **Enkripsi melindungi isi file**, bukan semuanya. Nama file, ukuran, struktur folder, dan waktu upload tetap terlihat di Drive. Kalau nama file pun rahasia, beri nama netral atau bungkus dulu dalam arsip terenkripsi.

---

## 5. Langkah 3: Backup pertama yang terenkripsi

Di dashboard, klik **New upload**, pilih **Entire approved folder**, biarkan **When** di **Now**, lalu klik **Preview**:

![Jendela New upload dengan ringkasan preview: 11 file, 19,96 MB, tujuan My Drive / Jalantol / studio / Archive, dan daftar file](images/2026-12-24-backup-google-drive-dan-restore/06-preview-backup-terenkripsi.png)

*Preview sebelum upload. Periksa jumlah file, total ukuran, dan tujuannya. Di contoh ini perangkatnya bernama `studio` dan tujuannya `Archive`.*

Klik **Queue upload**. Tunggu sampai statusnya **Queue complete**:

![Dashboard Drive uploads dengan status Queue complete dan antrean kosong](images/2026-12-24-backup-google-drive-dan-restore/07-backup-pertama-selesai.png)

*Backup pertama selesai. Di panel kanan, **Source devices** menampilkan **Encryption on**, tanda bahwa kunci backup terbaca dan dipakai.*

Setiap upload yang selesai mencatat satu **snapshot**: daftar lengkap file pada saat itu. Snapshot inilah yang nanti kita pakai untuk restore.

---

## 6. Langkah 4: Jadwal otomatis setiap malam

Backup yang harus diingat-ingat akan terlupa. Buka menu **Schedules → New schedule**:

![Form New schedule: perangkat studio, Entire approved folder, tujuan Archive, When diisi Every day jam 02:00](images/2026-12-24-backup-google-drive-dan-restore/08-jadwal-baru.png)

*Pilihan **When**: **Watch for changes** (backup setiap ada perubahan), **Every day**, atau **Sundays**, dengan jam lokal perangkat sumber. Kotak di bawahnya mengingatkan bahwa upload jadwal ini terenkripsi.*

Untuk pemula saya sarankan **Every day** jam **02:00**, saat laptop biasanya tidak dipakai. Klik **Preview**, periksa ringkasannya, lalu simpan:

![Daftar Scheduled folders berisi Entire source, studio, Archive, daily@02:00, dengan jadwal berikutnya besok jam 2 pagi](images/2026-12-24-backup-google-drive-dan-restore/09-jadwal-tersimpan.png)

*Jadwal tersimpan. Terlihat kapan backup berikutnya berjalan. **Run now** menjalankannya saat itu juga.*

Beberapa hal yang perlu diketahui:

- Jadwal hanya berjalan kalau **agent Jalantol menyala**. Kalau laptop mati atau tidur jam 2 pagi, backup yang terlewat **langsung berjalan begitu agent menyala lagi**, satu kali saja, lalu jadwal kembali ke jam 2 berikutnya. Dengan **Launch Jalantol when I sign in**, artinya backup menyusul tak lama setelah kamu login.
- **Watch for changes** cocok untuk folder yang sering berubah, misalnya folder kerja. Jalantol hanya meng-upload file yang berubah. Lewat **Upload settings** kamu bisa mengatur agar file yang baru saja ditulis ditunggu dulu sebelum di-upload.
- File yang tidak berubah **tidak di-upload ulang**. Snapshot baru memakai ulang salinan yang sudah ada di Drive.

---

## 7. Langkah 5: Buktikan backup-nya bisa dipulihkan

Ini inti artikel ini. Buka menu **Recovery**:

![Recovery: Backup health 11 verified, peringatan kuning Never proven select Test restore dan No recovery kit exported yet, tombol Turn on monthly test restore, serta tombol Reconnect, Check Drive copies, Test restore, Verify contents, Export recovery kit](images/2026-12-24-backup-google-drive-dan-restore/10-recovery-belum-terbukti.png)

*Dua tulisan kuning: **Never proven · select Test restore** dan **No recovery kit exported yet**. Jalantol jujur: upload memang sudah terverifikasi, tapi belum pernah ada restore sungguhan yang membuktikan semuanya bisa dikembalikan, dan belum ada recovery kit untuk hari buruk.*

Ada tiga tingkat pemeriksaan, dari yang paling ringan:

| Tombol | Yang dicek | Biaya |
| --- | --- | --- |
| **Check Drive copies** | Metadata setiap versi di Drive: ukuran, lokasi, checksum. Tidak mengunduh isi. | Ringan, tapi satu permintaan API per versi |
| **Verify contents** | Mengunduh sebagian objek, mendekripsi kalau terenkripsi, dan memeriksa checksum-nya, tanpa menyimpan hasilnya. Setiap klik melanjutkan ke objek berikutnya. | Memakai kuota internet sebesar objek yang dicek |
| **Test restore** | Me-restore **satu file kecil** dari ujung ke ujung: unduh, dekripsi, cek checksum, lalu tulis ke folder restore. | Kecil, cukup satu file |

🆕 **Test restore** adalah yang menghapus tulisan kuning pertama. Klik, lalu konfirmasi:

![Dialog Test restore: Restore one small backed-up file end to end: download, decrypt, check its checksum and write it to the restore folder](images/2026-12-24-backup-google-drive-dan-restore/11-test-restore-konfirmasi.png)

*Konfirmasi Test restore. Jalantol memilih satu file kecil yang sudah terverifikasi secara acak.*

Dashboard menunggu hasilnya, lalu memberi tahu lulus atau gagal di bagian bawah layar:

![Notifikasi Test restore passed beserta nama file, dan Backup health menampilkan Last proven restore: just now](images/2026-12-24-backup-google-drive-dan-restore/12-test-restore-lulus.png)

*Notifikasi **Test restore passed · Pajak/SPT-Tahunan-2025.pdf**, dan **Backup health** kini menulis **Last proven restore: just now**. Bukti nyata bahwa jalur unduh, dekripsi, dan tulis berfungsi dengan kunci yang kamu pakai. Kalau gagal, notifikasinya menyebut penyebabnya.*

Restore folder atau file biasa yang berhasil ke perangkat yang sama (bagian 8) juga dihitung sebagai bukti, jadi tulisan ini tetap segar selama kamu rutin me-restore.

Supaya tidak perlu ingat, klik **Turn on monthly test restore**. Sebulan sekali Jalantol me-restore satu file kecil secara acak dan mencatat hasilnya di tempat yang sama:

![Backup health dengan Last proven restore just now, Recovery kit just now up to date copy on Drive just now, Monthly test restore on, dan Recovery kit kept on Drive after new snapshots](images/2026-12-24-backup-google-drive-dan-restore/13-uji-bulanan-aktif.png)

*Tulisan **Monthly test restore on** menandakan pemeriksaan bulanan aktif. Baris **Recovery kit** dan tulisan **Recovery kit kept on Drive** kita bahas di bagian 9. Pengaturan yang sama ada di **Upload settings → Verify a random backup each month**, satu-satunya cara di 0.8.1.*

Setelah tes lulus, **buka sendiri file hasil restore-nya** di folder restore. Mesin bisa memeriksa checksum, tapi hanya kamu yang tahu apakah PDF itu memang dokumen yang benar.

---

## 8. Langkah 6: Restore folder dari snapshot lama

Skenario sehari-hari: seminggu setelah backup pertama, kamu mengubah satu spreadsheet, menambah dua file, dan **menghapus `Laporan-Q3.docx`**. Lalu kamu sadar laporan itu masih dibutuhkan.

Buka menu **Backups**:

![Menu Backups dengan dua snapshot: #2 dan #1, masing-masing dengan tombol Restore folder dan Compare](images/2026-12-24-backup-google-drive-dan-restore/14-daftar-snapshot.png)

*Setiap baris adalah satu snapshot: nomor, perangkat, jumlah file, dan tujuan. Snapshot terbaru ada di atas.*

### 8.1 Bandingkan dulu

Klik **Compare** pada snapshot lama (#1), pilih snapshot pembanding, lalu klik **Compare**:

![Dialog Compare snapshots: Added natal-01.jpg, Changed Anggaran-2027.xlsx, Removed Laporan-Q3.docx, Added Proposal-Klien-Baru.docx](images/2026-12-24-backup-google-drive-dan-restore/15-bandingkan-snapshot.png)

*Perbedaan dari snapshot #1 ke #2: satu foto dan satu proposal ditambahkan, satu spreadsheet berubah, dan **Laporan-Q3.docx dihapus**. Sekarang kita tahu snapshot mana yang masih menyimpannya.*

### 8.2 Restore

Tutup dialognya. Pada snapshot **#1**, klik **Restore folder**:

![Dialog Restore folder: Download verified copies into a new restore directory, dengan pilihan Destination studio](images/2026-12-24-backup-google-drive-dan-restore/16-restore-folder.png)

*Pilih perangkat tujuan. Untuk backup terenkripsi, perangkat tujuan harus memakai kunci backup yang sama.*

Klik **Restore**. Progresnya bisa dipantau di **Activity log**:

![Activity log: studio restore, Restored 11 files to studio / restore-snapshot-1-…](images/2026-12-24-backup-google-drive-dan-restore/17-activity-restore-selesai.png)

*`Restored 11 files`: seluruh isi snapshot #1 sudah diunduh, didekripsi, dan dicek checksum-nya.*

Hasilnya masuk ke folder **baru** di dalam folder restore. Folder asli tidak disentuh sama sekali:

![PowerShell Get-ChildItem di D:\Jalantol-Restores: folder restore-snapshot-1-… berisi 11 file termasuk Kerja\Laporan-Q3.docx, satu folder restore-test-… hasil Test restore, dan file recovery kit](images/2026-12-24-backup-google-drive-dan-restore/18-isi-folder-restore.png)

*Isi folder restore. `Kerja\Laporan-Q3.docx` kembali. 🆕 Nama foldernya menjelaskan isinya: `restore-snapshot-1-<tanggal>-<jam>-…` untuk snapshot #1, `restore-test-…` untuk Test restore, dan `restore-file-…` untuk satu file dari Drive history. File `.jtkit` adalah recovery kit dari langkah berikutnya. (Di 0.8.1 namanya hanya `restore-<angka>-…`.)*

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

![Dialog Export recovery kit: Write an encrypted catalog to the restore folder on this device. Keep your keys separately](images/2026-12-24-backup-google-drive-dan-restore/19-ekspor-recovery-kit.png)

*Di komputer sungguhan, Windows akan meminta konfirmasi dengan Windows Hello atau PIN sebelum kit ditulis. Ini salah satu tindakan yang dilindungi otorisasi sistem operasi.*

Setelah dikonfirmasi, Jalantol menunjukkan di mana kit-nya ditulis:

![Dialog Recovery kit saved: studio, D:\Jalantol-Restores\jalantol-studio-2026-12-24-223318.jtkit, saran menyimpan salinan di luar komputer, dan tombol Download a copy](images/2026-12-24-backup-google-drive-dan-restore/20-recovery-kit-tersimpan.png)

*Kit ditulis ke folder restore dengan nama `jalantol-<perangkat>-<tanggal>-<jam>.jtkit`, jadi mudah tahu mana yang terbaru. (Di 0.8.1 namanya memakai angka detik, misalnya `jalantol-studio-1798120011.jtkit`.)*

Sekarang yang terpenting: **pindahkan kit itu keluar dari laptop**, misalnya ke flashdisk, harddisk eksternal, atau cloud lain. Kit yang hanya ada di laptop yang hilang tidak ada gunanya.

🆕 Klik **Download a copy** untuk langsung menyimpannya ke tempat lain: di browser, kit diunduh seperti file biasa; di aplikasi desktop, jendela **Save** terbuka sehingga kamu bisa langsung memilih flashdisk. Tombol ini hanya muncul untuk perangkat yang sedang kamu buka dashboard-nya.

Setelah itu, **Backup health** menulis **Recovery kit: just now · up to date** (lihat gambar di bagian 7). Kalau ada snapshot baru setelah kit terakhir, tulisannya berubah kuning, misalnya **Recovery kit: 12 days ago · 3 newer snapshots are not in it**. Itu tanda saatnya ekspor ulang.

### 9.1 🆕 Biarkan kit-nya menyusul sendiri di Drive

Ekspor manual mudah terlupa. Di **Backup health**, klik **Keep a recovery kit on Drive** (atau centang pengaturan yang sama di **Upload settings**). Windows meminta konfirmasi Windows Hello sekali, karena mulai saat itu agent boleh mengekspor kit sendiri.

Setelah aktif, setiap kali ada snapshot baru, agent mengekspor kit (paling sering sejam sekali) dan menyalinnya ke **My Drive / Jalantol / Recovery kits / *nama-perangkat***. Dua kit terbaru disimpan di sana, yang lebih lama dibuang ke Trash Drive. Baris di Backup health menjadi **Recovery kit: just now · up to date · copy on Drive just now**.

> 🔐 Kit di Drive tetap terenkripsi dengan kunci recovery, dan kunci itu **tidak pernah** ikut ke Drive. Siapa pun yang bisa membuka Drive-mu tetap tidak bisa membaca kit tanpa kunci dari password manager. Karena itu, jangan simpan kunci recovery di Google Drive yang sama.

Dengan fitur ini, laptop hilang tanpa flashdisk pun tidak masalah: kit terbaru menunggu di Drive (bagian 10).

Kapan perlu ekspor ulang secara manual?

- Saat baris **Recovery kit** berwarna kuning dan kit di Drive tidak aktif.
- Setelah backup penting, misalnya akhir bulan.
- Setelah **Repair damaged versions**, karena kit lama merujuk ke ID file Drive yang lama.
- Sebelum meng-update Jalantol ke versi baru.

### 9.2 Pastikan kit-nya bisa dibuka

Kit yang belum pernah dibuka sama nilainya dengan backup yang belum pernah di-restore. Untungnya, membuka kit bisa dilakukan **offline**, tanpa Google sama sekali. 🆕 `--summary` menampilkan isinya sebagai tabel:

```powershell
# Kunci recovery dari drive keys set recovery, atau dari $env:JALANTOL_RECOVERY_KEY
.\jalantol.exe drive unpack .\jalantol-studio-2026-12-24-223318.jtkit --summary
```

![drive unpack --summary: Recovery kit for studio, 14 versions, 0 flagged, dan tabel snapshot 2 dan 1 dengan tanggal, tujuan Archive, jumlah file, dan ukuran](images/2026-12-24-backup-google-drive-dan-restore/21-ringkasan-kit-offline.png)

*Kit berhasil dibuka dengan kunci recovery. Tabelnya menampilkan snapshot #2 (12 file, 22.9 MB) dan #1 (11 file, 20.0 MB), sama dengan yang terlihat di menu Backups. Nomor di kolom **Snapshot** inilah yang dipakai `restore-kit --snapshot`.*

Kalau kuncinya salah atau kit-nya rusak, `unpack` gagal dan tidak menampilkan apa pun.

Butuh detail per file, misalnya nomor versi untuk `restore-kit --version`? Buka kit lengkap ke file JSON lines. `unpack` tidak pernah menimpa file yang sudah ada:

```powershell
.\jalantol.exe drive unpack .\jalantol-studio-2026-12-24-223318.jtkit .\inventory.jsonl
```

> ⚠️ File `inventory.jsonl` hasil `unpack` **tidak terenkripsi**. Isinya nama file, ukuran, checksum, dan ID Drive. Hapus setelah selesai mengecek, atau simpan di tempat yang sama amannya dengan dokumen pribadimu. `--summary` tidak menulis file apa pun.

---

## 10. Skenario A: laptop hilang, pulihkan di laptop baru

Hari buruk itu datang. Laptop lama hilang, dan kamu punya laptop baru. Inilah saatnya semua persiapan tadi terbayar.

**Yang kamu butuhkan:**

- Akun Google yang sama, dan **OAuth client JSON yang sama** (project Google Cloud yang sama).
- `JALANTOL_RECOVERY_KEY` dan `JALANTOL_BACKUP_KEY` dari password manager.
- File `.jtkit` dari flashdisk atau cloud, **atau** kit yang disimpan otomatis di Drive (bagian 9.1).

**Langkah-langkahnya:**

1. Pasang Jalantol di laptop baru seperti di [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
2. Hubungkan Google dengan client JSON yang sama, lewat langkah **1 Google Drive** di aplikasi desktop atau lewat terminal:

   ```powershell
   .\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.apps.googleusercontent.com.json"
   ```

   Akun Google yang berbeda akan ditolak saat restore, karena objek di Drive terikat ke akun pemiliknya. Catat **vault recovery code** laptop baru ini juga (bagian 2).

3. Simpan kedua kunci di laptop baru (bagian 4.1), atau isi di environment.

### 10.1 🆕 Lewat aplikasi desktop

Di layar setup, buka **Restore from a recovery kit (new computer)**:

![Aplikasi desktop: Restore from a recovery kit (new computer), dengan kolom Recovery kit berisi E:\Cadangan\jalantol-studio-2026-12-24-223318.jtkit, Recovery key, tombol Show snapshots, pilihan Snapshot #2 12 files, Backup key, Restore into D:\Pulihan, dan tombol Restore snapshot](images/2026-12-24-backup-google-drive-dan-restore/22-desktop-restore-kit.png)

1. **Recovery kit**: klik **Browse** dan pilih file `.jtkit` dari flashdisk. 🆕 Atau klik **Find on Drive**: Jalantol mencari kit yang disimpan otomatis di Drive dan mengunduh yang terbaru. Kalau ada beberapa komputer, pilih komputer yang hilang dari daftar.
2. **Recovery key**: kosongkan kalau sudah disimpan di langkah 3, atau tempel dari password manager.
3. Klik **Show snapshots**, lalu pilih snapshot di **Snapshot**. Snapshot terbaru ada di atas.
4. **Backup key**: untuk backup terenkripsi. Kosongkan kalau sudah disimpan.
5. **Restore into**: pilih folder tujuan, lalu klik **Restore snapshot**.

Jalantol membuat folder baru `Restored snapshot 2` di dalam folder tujuan, mengunduh dan memeriksa setiap file, lalu membuka folder itu di Explorer. Selama berjalan, baris progres seperti `Restored 120 of 4000 files (2.1 GB of 30 GB)` diperbarui setiap beberapa detik. Tombol **Stop restore** menghentikannya; file yang sudah terverifikasi tetap ada di folder baru itu.

### 10.2 Lewat terminal

🆕 Kit-nya disimpan otomatis di Drive? Ambil dulu yang terbaru:

```powershell
.\jalantol.exe drive fetch-kit
.\jalantol.exe drive fetch-kit --device studio D:\Arsip-Aman\studio.jtkit
```

![Bantuan drive fetch-kit: Download a device's newest recovery kit from Google Drive, dengan opsi --device dan --json](images/2026-12-24-backup-google-drive-dan-restore/26-bantuan-fetch-kit.png)

*Tanpa `--device`, `fetch-kit` menampilkan komputer mana saja yang punya kit di Drive. Kit yang diunduh dicek dengan SHA-256 yang dicatat saat upload.*

Lihat isi kit dan pilih snapshot-nya (bagian 9.2), lalu restore ke folder **baru**:

```powershell
.\jalantol.exe drive restore-kit E:\Cadangan\jalantol-studio-2026-12-24-223318.jtkit D:\Pulihan --snapshot 2
```

🆕 Hanya butuh satu file? Sebut path-nya seperti di backup. Tanpa `--snapshot`, Jalantol mengambil versi terbarunya. Dengan `--snapshot`, versi yang ada di snapshot itu:

```powershell
.\jalantol.exe drive restore-kit E:\Cadangan\jalantol-studio-2026-12-24-223318.jtkit D:\Pulihan-Laporan --path "Kerja/Laporan-Q3.docx" --snapshot 1
```

Masih bisa juga memilih satu versi berdasarkan nomornya, yaitu kolom `id` di baris `inventory.jsonl` yang berisi `job` dengan path file tersebut: `--version 7`.

![Bantuan drive restore-kit: Restore a snapshot, one file or one version directly from a portable recovery kit into a new directory, dengan opsi --snapshot, --path, dan --version](images/2026-12-24-backup-google-drive-dan-restore/23-bantuan-restore-kit.png)

*`restore-kit` mengunduh langsung dari Drive berdasarkan isi kit, ke direktori baru. Pilih `--snapshot` untuk satu folder utuh, `--path` untuk satu file, atau `--version` untuk satu versi tertentu.*

### 10.3 Setelah pulih

1. Buka beberapa file hasil pemulihan dan pastikan semuanya utuh.
2. Untuk melanjutkan backup dari laptop baru, mulailah dengan **nama perangkat baru**, misalnya `laptop-baru`, dan backup pertama yang baru. Katalog lama tetap bisa kamu pulihkan dari kit kapan saja.

---

## 11. Skenario B: recovery kit pun tidak ada

Skenario terburuk: laptop hilang **dan** kamu belum pernah mengekspor recovery kit. Apakah datanya hilang? Tidak, selama kunci backup dan akun Google-nya masih ada.

### 11.1 🆕 Semua file sekaligus: `drive restore-drive`

Jalantol menandai setiap file yang di-upload dengan informasi secukupnya untuk dipulihkan tanpa katalog: jenisnya, ukuran aslinya, dan path tempat ia di-upload. `restore-drive` membaca folder **Jalantol / *nama-perangkat*** di Drive, lalu mengunduh **versi terbaru setiap file**, mendekripsinya, dan memeriksa checksum-nya. Empat file diunduh sekaligus.

Lihat dulu isinya tanpa mengunduh apa pun:

```powershell
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive restore-drive --device studio --list
```

Lalu pulihkan:

```powershell
.\jalantol.exe drive keys set backup
.\jalantol.exe drive restore-drive --device studio D:\Pulihan
```

![Bantuan drive restore-drive: Restore the newest copy of every file a device uploaded, straight from Google Drive, dengan opsi --device, --dest, --before, --resume, dan --list](images/2026-12-24-backup-google-drive-dan-restore/24-bantuan-restore-drive.png)

*`--device` adalah nama perangkat yang dulu dipakai untuk backup. `--dest Archive` membatasi ke satu folder tujuan, `--before` mengambil kondisi sebelum tanggal tertentu, dan `--resume` melanjutkan restore yang terputus.*

Hasilnya berbentuk ringkasan seperti `Restored and verified 12 of 12 files into D:\Pulihan`. Yang perlu diketahui:

- File yang sudah kamu hapus di laptop tetap ikut kembali, karena salinannya masih ada di Drive.
- Tanpa pilihan lain, hanya versi **terbaru** yang diambil. Ringkasan menyebutkan berapa versi lama yang tertinggal (`older versions left on Drive`).
- Kena ransomware tanggal 20 dan file di laptop terlanjur ter-backup dalam keadaan teracak? Ambil kondisi sebelum hari itu: `--before 2026-12-20` (tengah malam waktu lokal), jam lokal 🆕 `--before "2026-12-20 08:00"`, atau RFC 3339 seperti `--before 2026-12-20T08:00:00+07:00`. Kamu juga bisa menjalankan `--timeline` untuk melihat daftar run dan `--compare FOLDER` untuk membuktikan file pulihan. Langkah lengkapnya ada di [Selamat dari ransomware](2026-12-25-0230-blog-selamat-dari-ransomware-pulihkan-file-dari-google-drive.md).
- Koneksi putus di tengah jalan? Jalankan perintah yang sama dengan `--resume` ke folder yang sama. File yang sudah terverifikasi dilewati.
- Kalau ada file yang gagal diperiksa, misalnya kuncinya salah atau objek di Drive berubah, semua file lain tetap dipulihkan dan file yang gagal disebutkan satu per satu di bawah `Failed:`.
- File yang namanya diubah atau dipindah lewat website Google Drive ditandai `renamed or moved in Drive after upload` dan tidak dipulihkan dengan nama barunya. Recovery kit memulihkannya dengan path aslinya.
- Kalau **Reuse verified content** aktif, path yang memakai ulang objek path lain meninggalkan file kecil `.jtref` di foldernya sendiri. Biarkan file itu: dengan file itulah `restore-drive` tahu path tersebut ada.

### 11.2 Satu file tanpa login: `drive recover`

Kalau login Google pun tidak memungkinkan, satu file masih bisa dibuka:

**Kalau backup-nya tidak terenkripsi**, buka Google Drive di browser, masuk ke folder **Jalantol / *nama-perangkat* / *tujuan***, lalu unduh file-filenya seperti biasa.

**Kalau backup-nya terenkripsi:**

1. Di Google Drive (web), buka file `.jtenc` yang ingin dipulihkan, lalu unduh.
2. Catat **ID file Drive**-nya dari alamat di browser. Bentuknya `https://drive.google.com/file/d/<ID>/view`, dan bagian `<ID>` itulah yang dibutuhkan.
3. Dengan kunci backup tersimpan (atau di `$env:JALANTOL_BACKUP_KEY`), jalankan:

   ```powershell
   .\jalantol.exe drive recover --drive-id <ID> .\Laporan-Q3.docx.jtenc .\Laporan-Q3.docx
   ```

![Bantuan drive recover: Decrypt a downloaded .jtenc file even if the local catalog was lost, dengan --drive-id](images/2026-12-24-backup-google-drive-dan-restore/25-bantuan-recover.png)

*`drive recover` tidak butuh katalog, kit, maupun login Google. Cukup file `.jtenc`, ID Drive aslinya, dan kunci backup.*

Kenapa ID Drive diperlukan? Setiap potongan terenkripsi "terkunci" ke ID file aslinya, sehingga file tidak bisa ditukar diam-diam. Akibatnya, **salinan** file yang kamu buat di Drive punya ID baru dan tidak bisa dipakai. Selalu gunakan file aslinya.

Pelajarannya tetap sama: **simpan recovery kit**, paling mudah dengan **Keep a recovery kit on Drive**. Dengan kit, kamu bisa memilih snapshot mana pun dengan nama file persis seperti dulu. Tanpa kit, `restore-drive` tetap menyelamatkan isinya, dari versi terbaru atau dari sebelum tanggal tertentu.

> ℹ️ `restore-drive` juga bisa memulihkan file yang di-upload Jalantol 0.8.1, karena versi itu sudah menandai setiap file dan folder. Bedanya: file dari 0.8.1 belum mencatat path dan checksum aslinya, jadi file biasa diperiksa dengan checksum Google Drive saja, dan file yang dipindah di Drive dipulihkan dengan nama barunya. Path yang memakai ulang objek path lain lewat **Reuse verified content** di 0.8.1 juga belum punya file `.jtref`, sehingga tidak ikut. Untuk semua itu, recovery kit tetap jalan paling aman.

---

## 12. Checklist bulanan 10 menit

Simpan daftar ini di kalender, misalnya setiap tanggal 1:

- [ ] **Recovery → Backup health**: jumlah *flagged versions* `0`, *Last proven restore* belum lewat sebulan, dan **Monthly test restore on**. (🆕 Ikon tray Jalantol di Windows/Mac/Linux juga menampilkan jumlah alert seperti `Open Jalantol (1 alert)` jika ada upload ditahan, OAuth kadaluarsa, atau salinan rusak.)
- [ ] Pastikan jadwal backup tidak diam-diam berhenti karena aplikasi OAuth Google masih berstatus **Testing** (refresh token otomatis mati setiap 7 hari dengan error `invalid_grant`). Di komputer tanpa layar, jalankan `jalantol drive status --device NAMA --check --max-age 48h` (🆕) untuk deteksi otomatis.
- [ ] Klik **Test restore**, tunggu **Test restore passed**, lalu buka file hasilnya.
- [ ] Klik **Verify contents** satu kali.
- [ ] **Backups**: snapshot terbaru bertanggal kemarin atau hari ini (kalau jadwal harian).
- [ ] Baris **Recovery kit** menulis **copy on Drive** yang belum lewat seminggu. Kalau fitur itu tidak aktif dan barisnya kuning: **Export recovery kit**, klik **Download a copy** ke flashdisk atau cloud lain, lalu hapus kit lama yang sudah tidak perlu.
- [ ] Jalankan `drive unpack <kit> --summary` pada kit di flashdisk: snapshot terbarunya harus ada di tabel.
- [ ] Pastikan kunci backup, kunci recovery, dan vault recovery code masih bisa kamu buka di password manager **dari perangkat lain**. Sidik jari di `drive keys status` harus sama dengan kunci di password manager.
- [ ] Setahun sekali: latihan Skenario A di komputer lain, dengan folder uji kecil.

---

## 13. Troubleshooting dan FAQ

| Masalah | Penyebab dan solusi |
| --- | --- |
| `--encrypt requires JALANTOL_BACKUP_KEY (or run jalantol drive keys set backup)` | Agent dijalankan dengan enkripsi, tapi kunci belum tersimpan maupun ada di environment. Jalankan `drive keys set backup` (bagian 4.1), lalu jalankan ulang agent. |
| `Set JALANTOL_RECOVERY_KEY on the source and restart the agent, or run jalantol drive keys set recovery there` saat ekspor kit | Komputer sumber belum punya kunci recovery. `drive keys set recovery` di komputer itu langsung berlaku tanpa restart. Kalau memakai variabel environment, agent perlu dijalankan ulang. |
| `a different backup key is already stored` | Komputer ini sudah menyimpan kunci backup lain. Cocokkan sidik jarinya dengan `drive keys status`. Ganti dengan `--replace` hanya kalau backup lama tidak lagi butuh kunci lamanya, atau kunci lamanya tetap ada di password manager. |
| `set JALANTOL_RECOVERY_KEY or run jalantol drive keys set recovery` saat `unpack` | Kunci recovery belum tersedia. Simpan dengan `drive keys set recovery`, atau isi variabelnya. |
| `No verified file to restore yet` saat Test restore | Belum ada upload yang selesai dan terverifikasi. Jalankan backup dulu. |
| Backup tiba-tiba berhenti dan diminta login ulang (`invalid_grant`) | Untuk aplikasi Google Cloud berstatus **Testing**, Google otomatis mencabut refresh token setelah **7 hari**. Jalankan `drive login` lagi lalu **Recovery → Reconnect**, dan pertimbangkan memindahkan aplikasi OAuth di Google Cloud Console → *Audience* ke *In production* supaya tidak kadaluarsa tiap minggu. |
| `sign into the original Google account` saat `restore-kit` | Kamu login dengan akun Google lain. Backup terikat ke akun aslinya. Jalankan `drive logout`, lalu `drive login` dengan akun yang benar. |
| `catalog mismatch. Keep the same account, source, encryption mode and backup key or choose a new device name` | Akun, folder sumber, mode enkripsi, atau kunci backup berbeda dari yang dipakai sejak awal untuk nama perangkat ini. Kembalikan pengaturan aslinya, atau mulai dengan nama perangkat baru. |
| `choose a new output folder` | `restore-kit` dan `restore-drive` hanya menulis ke folder yang belum ada. Pilih nama folder baru. |
| `no Jalantol/<perangkat> folder made by Jalantol in this Drive account` | Nama perangkat di `restore-drive --device` salah, atau kamu login dengan akun Google lain. Lihat nama folder di **My Drive / Jalantol** lewat browser. |
| `wrong backup key, or the object was changed` | Kunci backup berbeda dari yang dipakai saat upload. Cocokkan sidik jari di `drive keys status`. |
| `this is not the key the backups of <perangkat> were made with` saat `keys set backup` | Kunci yang kamu tempel bukan kunci yang dipakai backup perangkat itu di komputer ini. Periksa lagi di password manager. Gunakan `--replace` hanya kalau memang sengaja mengganti kunci. |
| `choose a new output folder, or add --resume` | `restore-drive` tidak menulis ke folder yang sudah ada, kecuali untuk melanjutkan restore yang terputus dengan `--resume`. |
| `renamed or moved in Drive after upload` | File di Drive dipindah atau diganti namanya lewat website Google Drive. Kembalikan nama dan foldernya, atau pulihkan dengan recovery kit. |
| `no recovery kit of <perangkat> on Drive` | Fitur **Keep a recovery kit on Drive** belum pernah aktif di komputer itu. Pakai kit dari flashdisk, atau `restore-drive`. |
| Ada versi yang ditandai di **Review** | File berubah saat di-upload, atau salinan di Drive diubah, dipindah, atau dibuang. Periksa daftarnya. **Check Drive copies** memeriksa semua versi. |

**Apakah Google bisa membaca file terenkripsi saya?** Tidak bisa membaca isinya. Isi file dienkripsi dengan XChaCha20-Poly1305 di komputermu sebelum dikirim. Google tetap melihat nama file, ukuran, dan struktur folder.

**Kalau kunci backup hilang, bisakah tim Jalantol membantu?** Tidak. Tidak ada pintu belakang dan tidak ada reset. Itulah sebabnya bagian 2 dan 3 sangat menekankan password manager.

**Bolehkah satu kunci backup dipakai di beberapa komputer?** Boleh, misalnya supaya komputer lain bisa me-restore backup terenkripsi milik komputer pertama. Yang penting setiap komputer punya **nama perangkat** sendiri yang unik dan stabil.

**Apakah menghapus file di laptop ikut menghapusnya di Drive?** Tidak. Versi lama tetap ada di Drive dan di snapshot. Membersihkan riwayat lama hanya bisa dilakukan lewat **Storage → Review history** dan **Review Drive Trash**, masing-masing dengan pratinjau dan konfirmasi.

---

## 14. Contekan

```powershell
# 1. Buat kunci (sekali), lalu simpan di password manager
.\jalantol.exe drive keygen    # -> kunci backup
.\jalantol.exe drive keygen    # -> kunci recovery

# 2. Simpan kunci di vault komputer ini (prompt tersembunyi + Windows Hello)
.\jalantol.exe drive keys set backup
.\jalantol.exe drive keys set recovery
.\jalantol.exe drive keys status

# 3. Catat ulang vault recovery code kapan saja
.\jalantol.exe drive unlock --show-recovery-code

# 4. Jalankan backup terenkripsi (atau .\jalantol-desktop.exe dan centang enkripsi)
.\jalantol.exe drive run "D:\Dokumen Penting" --device pc-rumah --restore-dir "D:\Jalantol-Restores" --encrypt

# 5. Biarkan kit menyusul di Drive: Backup health -> Keep a recovery kit on Drive
#    Cek recovery kit secara offline
.\jalantol.exe drive unpack .\jalantol-pc-rumah-2026-12-24-223318.jtkit --summary

# 6. Laptop hilang: ambil kit dari Drive, lalu pulihkan satu snapshot atau satu file
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive fetch-kit --device pc-rumah .\jalantol-pc-rumah-2026-12-24-223318.jtkit
.\jalantol.exe drive restore-kit .\jalantol-pc-rumah-2026-12-24-223318.jtkit D:\Pulihan --snapshot 2
.\jalantol.exe drive restore-kit .\jalantol-pc-rumah-2026-12-24-223318.jtkit D:\Pulihan-Laporan --path "Kerja/Laporan-Q3.docx"

# 7. Tanpa kit: lihat dulu, lalu pulihkan versi terbaru (atau sebelum tanggal tertentu)
.\jalantol.exe drive restore-drive --device pc-rumah --list
.\jalantol.exe drive restore-drive --device pc-rumah D:\Pulihan
.\jalantol.exe drive restore-drive --device pc-rumah --before 2026-12-20 D:\Pulihan-Sebelum-20
.\jalantol.exe drive restore-drive --device pc-rumah --resume D:\Pulihan   # setelah terputus

# 8. Tanpa login: satu file .jtenc yang diunduh dari Drive
.\jalantol.exe drive recover --drive-id <ID> .\file.jtenc .\file-asli

# 9. Monitoring otomatis tanpa buka dashboard (kode keluar 6 jika ada masalah / backup macet)
.\jalantol.exe drive status --device pc-rumah --check --max-age 48h
.\jalantol.exe drive status --device pc-rumah --json
```

---

Backup yang baik bukan yang paling canggih, tapi yang **sudah pernah kamu coba pulihkan**. Luangkan 30 menit hari ini untuk kunci, jadwal, dan satu uji restore, lalu 10 menit setiap bulan. Kalau suatu hari laptopmu hilang, kamu akan berterima kasih pada dirimu sendiri. Kalau ada langkah yang membingungkan, kabari kami supaya panduan ini bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Diperbarui untuk Jalantol 0.8.6 (bagian 🆕 tambahan dari 0.8.5–main; screenshot awal diambil pada build 0.8.2 dengan dashboard asli Jalantol dan **server Google Drive simulasi**).* Screenshot dashboard diambil dari dashboard asli Jalantol (agent, katalog terenkripsi, dan halaman web yang sama) yang dijalankan di lingkungan uji repository dengan **server Google Drive simulasi**. Karena itu, angka kapasitas, nama perangkat `studio`, dan isi folder adalah data demo, bukan akun sungguhan. Semua langkah benar-benar dijalankan: upload, jadwal, snapshot, compare, restore folder, test restore, verifikasi, ekspor dan unduh kit, serta pemeriksaan bulanan. Screenshot PowerShell berisi output asli build Windows Jalantol, termasuk `drive keygen` dan `drive unpack --summary` pada kit hasil ekspor tadi. Screenshot aplikasi desktop adalah halaman setup aslinya yang dibuka di browser, dengan jawaban dari aplikasi desktop diganti data uji; daftar snapshot di wizard restore diambil dari kit yang sama. Kunci dan kode di gambar hanya contoh. Di screenshot, folder kerja ditampilkan sebagai `D:\Jalantol-Restores` dan `D:\Arsip-Aman`. Di komputer sungguhan, menyimpan kunci, menampilkan vault recovery code, ekspor kit, dan beberapa tindakan lain meminta konfirmasi Windows Hello, yang tidak muncul di lingkungan uji. `drive restore-kit`, `drive restore-drive`, `drive fetch-kit`, dan `drive recover` hanya ditampilkan bantuannya karena membutuhkan akun Google dan file Drive sungguhan; semuanya diuji otomatis terhadap server Drive simulasi di repository, termasuk `restore-drive` dan `fetch-kit` lewat program `jalantol` hasil build.*
