---
title: "Selamat dari Ransomware: Mencegah, Menyadari, dan Memulihkan File dari Backup Google Drive"
date: 2026-12-25 02:30
author: Tim pengembang Jalantol
version: Jalantol 0.8.4
tags: [tutorial, ransomware, keamanan, google-drive, backup, restore, windows, pemula]
---

# Selamat dari Ransomware

Halo lagi, teman-teman komunitas! 👋

Bayangkan pagi ini kamu membuka folder **Dokumen Penting**, lalu tidak ada satu file pun yang bisa dibuka. Foto Lebaran tidak muncul, PDF KTP rusak, laporan kantor berisi huruf acak. Di folder yang sama ada file baru berjudul **BACA-INI-UNTUK-MEMULIHKAN-FILE.txt**, isinya meminta tebusan dalam 72 jam.

Itulah **ransomware**: program jahat yang mengacak (mengenkripsi) file-mu, lalu meminta uang untuk kuncinya. Membayar tebusan tidak menjamin file kembali, dan membuatmu jadi target berikutnya. Jalan keluar yang paling bisa diandalkan adalah **backup yang bersih, yang tidak ikut teracak**.

Di [artikel backup Google Drive](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) kita sudah memasang backup terenkripsi, jadwal, uji restore, dan recovery kit. Artikel ini melanjutkannya dengan skenario yang lebih kejam: **laptopnya tidak hilang, tapi isinya diacak, dan backup malam berikutnya sudah sempat meng-upload file yang teracak itu**.

Yang akan kita bahas:

- Kenapa backup biasa bisa ikut "tertular", dan kenapa backup Jalantol tidak.
- Tanda-tanda serangan yang terlihat di dashboard.
- Langkah pertama saat sadar kena: apa yang harus dilakukan dan apa yang **jangan**.
- Memulihkan dari **snapshot sebelum serangan**, lewat dashboard dan lewat terminal.
- **Membuktikan** bahwa file yang kembali benar-benar file yang lama.
- Pencegahan: pengaturan yang membuat serangan berikutnya tidak berbahaya.

Semua screenshot di artikel ini **asli**: serangan simulasi, backup, dan pemulihan yang benar-benar dijalankan. Di bagian akhir saya jelaskan bagaimana screenshot-nya dibuat.

> ⚠️ **Artikel ini bukan pengganti antivirus atau tim keamanan.** Kalau komputer kantor yang kena, laporkan dulu ke tim IT sebelum melakukan apa pun. Mereka mungkin perlu menyimpan bukti.

---

## Daftar isi

1. [Kenapa backup bisa ikut tertular](#1-kenapa-backup-bisa-ikut-tertular)
2. [Simulasi: folder yang diacak](#2-simulasi-folder-yang-diacak)
3. [Tanda-tanda serangan di dashboard](#3-tanda-tanda-serangan-di-dashboard)
4. [Langkah pertama: hentikan, jangan panik](#4-langkah-pertama-hentikan-jangan-panik)
5. [Pulihkan lewat dashboard: restore snapshot lama](#5-pulihkan-lewat-dashboard-restore-snapshot-lama)
6. [Pulihkan lewat terminal: `restore-drive --before`](#6-pulihkan-lewat-terminal-restore-drive---before)
7. [Buktikan file yang kembali adalah file yang lama](#7-buktikan-file-yang-kembali-adalah-file-yang-lama)
8. [Setelah pulih: bersihkan dulu, baru kembalikan](#8-setelah-pulih-bersihkan-dulu-baru-kembalikan)
9. [Pencegahan: supaya serangan berikutnya tidak berbahaya](#9-pencegahan-supaya-serangan-berikutnya-tidak-berbahaya)
10. [Jujur soal batasnya](#10-jujur-soal-batasnya)
11. [Troubleshooting dan FAQ](#11-troubleshooting-dan-faq)
12. [Contekan](#12-contekan)

---

## 1. Kenapa backup bisa ikut tertular

Ada dua jenis "backup" yang sering tertukar:

| Jenis | Cara kerja | Saat file diacak ransomware |
|---|---|---|
| **Sinkronisasi** (folder sync biasa) | Isi tujuan selalu disamakan dengan isi sumber | File teracak **menimpa** salinan yang bagus. Dalam hitungan menit, salinanmu ikut rusak. |
| **Backup berversi** (Jalantol ke Google Drive) | Setiap perubahan disimpan sebagai **versi baru**, versi lama tetap ada | File teracak menjadi versi terbaru, tetapi **versi sebelum serangan masih utuh** di Drive. |

Jalantol termasuk jenis kedua. Saat sebuah file berubah, Jalantol meng-upload **objek baru di samping objek lama**, tidak menimpanya. Setiap backup dicatat sebagai **snapshot** bertanggal. Jadi pertanyaan setelah serangan bukan "masih ada salinan atau tidak?", tetapi "**snapshot mana yang terakhir masih bersih?**"

Ada dua hal yang membuat ini bisa diandalkan:

- **Versi lama tidak pernah dihapus otomatis.** Merapikan riwayat (snapshot dan versi lama) selalu lewat tombol **Review history** di tab **Storage**: Jalantol menunjukkan dulu apa yang akan dihapus, dan baru dikerjakan setelah kamu setuju. Objek di Drive yang sudah tidak dipakai pun baru dipindah ke **Trash** Google Drive (bukan dihapus permanen) setelah kamu meninjaunya lewat **Review Drive Trash**, paling cepat 24 jam kemudian.
- **Ransomware mengacak file di laptop, bukan riwayat di Drive.** Ransomware biasa menyerang file yang bisa ia lihat di disk. Versi lama di Drive tidak ada di disk laptopmu.

> 💡 Ada pengecualian yang perlu kamu tahu: jenis ransomware tertentu juga mencari akses ke akun cloud. Kita bahas dengan jujur di [bagian 10](#10-jujur-soal-batasnya), termasuk cara memperkecil risikonya.

---

## 2. Simulasi: folder yang diacak

Untuk artikel ini saya membuat "ransomware" yang **tidak berbahaya**: sebuah skrip yang mengganti isi setiap file di satu folder uji dengan data acak, lalu meninggalkan catatan tebusan palsu. Hasilnya mirip dengan serangan sungguhan:

![Isi folder D:\Dokumen Penting setelah diacak: tujuh file dengan ukuran sedikit berubah dan waktu ubah yang sama, ditambah BACA-INI-UNTUK-MEMULIHKAN-FILE.txt berisi permintaan tebusan](images/2026-12-25-selamat-dari-ransomware/01-file-teracak.png)

*Perhatikan tiga hal. Semua file berubah **pada detik yang sama** (kolom `LastWriteTime`). Ukurannya sedikit bertambah. Dan ada satu file catatan baru. Pola "semua berubah sekaligus" inilah ciri khas ransomware.*

Kalau dibuka dengan editor hex, isi `Laporan-Q3.docx` tidak lagi dimulai dengan `50 4B` (tanda file Office yang sehat), melainkan byte acak. Word akan menolak membukanya.

Lalu skenario terburuknya terjadi: **jadwal backup malam berjalan** dan meng-upload file-file yang sudah teracak itu. Ini sangat mungkin terjadi di dunia nyata, karena ransomware sering bekerja diam-diam di malam hari, tepat sebelum jadwal backup.

---

## 3. Tanda-tanda serangan di dashboard

Buka dashboard Jalantol, lalu tab **Backups**. Sekarang ada dua snapshot: **#1** dari sebelum serangan dan **#2** dari backup sesudahnya.

![Tab Backups di dashboard Jalantol: snapshot #2 studio / Entire source dengan 8 file, dan snapshot #1 dengan 7 file, masing-masing dengan tombol Restore folder dan Compare](images/2026-12-25-selamat-dari-ransomware/02-dua-snapshot.png)

*Snapshot #2 berisi **8 file**, satu lebih banyak dari #1. File tambahannya adalah catatan tebusan.*

Klik **Compare** pada snapshot #2 dan bandingkan dengan #1:

![Dialog Compare snapshots: tujuh baris Changed (KTP-scan.pdf, Kartu-Keluarga.pdf, lebaran-01.jpg, lebaran-02.jpg, Anggaran-2027.xlsx, Laporan-Q3.docx, SPT-Tahunan-2025.pdf) dan satu baris Added BACA-INI-UNTUK-MEMULIHKAN-FILE.txt](images/2026-12-25-selamat-dari-ransomware/03-bandingkan-semua-berubah.png)

*Normalnya, dalam satu malam hanya satu-dua file yang berubah: laporan yang sedang kamu kerjakan, misalnya. Di sini **semua** file berubah, termasuk scan KTP dan foto Lebaran yang tidak pernah kamu sentuh berbulan-bulan, ditambah satu file teks baru. Itu alarm.*

Tanda lain yang patut dicurigai:

- **Daily budget** di panel kanan tiba-tiba melonjak, karena seluruh isi folder di-upload ulang.
- File dengan **ekstensi aneh** muncul di Compare sebagai `Added`, sementara file aslinya muncul sebagai `Removed`. Banyak ransomware mengganti nama `laporan.docx` menjadi `laporan.docx.locked` atau serupa, lalu menghapus yang asli. Dua-duanya tetap aman: file asli ada di snapshot lama.
- File catatan dengan nama seperti `README`, `DECRYPT`, `RESTORE`, atau `BACA-INI` muncul di banyak folder sekaligus.

> 💡 **Biasakan membuka Compare setelah sesuatu terasa aneh.** Hanya butuh beberapa detik, dan kamu langsung tahu snapshot mana yang terakhir masih bersih.

---

## 4. Langkah pertama: hentikan, jangan panik

Urutannya penting. Kerjakan dari atas:

1. **Putuskan komputer dari jaringan.** Cabut kabel LAN dan matikan Wi-Fi. Ini menghentikan ransomware menyebar ke komputer lain dan mengirim data ke luar.
2. **Hentikan upload baru.** Di dashboard, buka **Transfers** lalu klik **Pause all**. Kalau dashboard tidak bisa dibuka, cukup matikan komputernya. Yang penting: **jangan biarkan backup berikutnya berjalan berkali-kali dari komputer yang terinfeksi.** Satu backup teracak tidak merusak apa pun, tetapi kamu tidak mau menumpuk puluhan snapshot sampah.
3. **Jangan menghapus apa pun di Drive.** Jangan merapikan riwayat (**Review history**), jangan mengosongkan Trash Google Drive. Riwayat itu justru penyelamatmu.
4. **Jangan memulihkan ke komputer yang masih terinfeksi.** Ransomware yang masih berjalan akan mengacak file pulihanmu juga. Pulihkan dari komputer lain yang bersih, atau setelah komputer ini dibersihkan (lihat [bagian 8](#8-setelah-pulih-bersihkan-dulu-baru-kembalikan)).
5. **Catat kira-kira kapan serangan terjadi.** Waktu ubah file yang teracak (kolom `LastWriteTime` di screenshot tadi) memberi petunjuk. Kita memakainya untuk memilih snapshot.

> ⚠️ **Hati-hati dengan sinkronisasi antar perangkat.** Kalau kamu memakai `jalantol sync --replace` atau `--two-way` (misalnya dari artikel [DGX Spark ke Windows](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md)), hentikan jadwalnya dulu dengan `jalantol sync ... --unschedule` atau `jalantol schedules` untuk melihat daftarnya. Sinkronisasi menyamakan isi kedua sisi; dari perangkat yang terinfeksi, ia bisa menyebarkan file teracak ke perangkat yang sehat. Share Jalantol **read-only** secara default (tanpa `--write`), jadi perangkat lain tidak bisa menulis ke share-mu. Pertahankan begitu kecuali benar-benar perlu.

---

## 5. Pulihkan lewat dashboard: restore snapshot lama

Cara paling mudah, kalau katalog Jalantol di komputer itu masih utuh dan kamu bisa membuka dashboard dari komputer yang bersih.

Di tab **Backups**, klik **Restore folder** pada snapshot **#1**, snapshot terakhir sebelum serangan:

![Dialog Restore folder: Download verified copies into a new restore directory. An encrypted backup requires the same backup key on the destination. Pilihan Destination: studio, tombol Restore](images/2026-12-25-selamat-dari-ransomware/08-restore-snapshot-lama.png)

*Pilih perangkat tujuan, lalu **Restore**. Jalantol selalu memulihkan ke **folder baru**, tidak pernah menimpa folder yang teracak. Setiap file diunduh, didekripsi, dan diperiksa checksum-nya sebelum disimpan.*

Beberapa catatan:

- **Pilih snapshot yang benar.** Kalau kamu ragu, pakai **Compare** antara snapshot-snapshot sebelum serangan. Snapshot yang bersih tidak menunjukkan pola "semua berubah".
- **Pekerjaan di antara snapshot bersih dan serangan bisa hilang.** Kalau kamu sempat mengedit laporan sore hari dan serangan terjadi malam harinya, versi sore itu ikut teracak kalau belum ter-backup. Itu sebabnya jadwal backup yang sering itu penting (lihat [bagian 9](#9-pencegahan-supaya-serangan-berikutnya-tidak-berbahaya)).
- **Backup terenkripsi butuh kunci backup.** Perangkat tujuan harus punya kunci backup yang sama. Lihat bagian 4 di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md).

---

## 6. Pulihkan lewat terminal: `restore-drive --before`

Bagaimana kalau komputer yang terinfeksi harus diinstal ulang, katalognya ikut hilang, dan kamu tidak sempat menyimpan recovery kit? Masih bisa. `jalantol drive restore-drive` membaca file langsung dari folder **Jalantol / *nama-perangkat*** di Drive, tanpa katalog dan tanpa kit.

Kerjakan di **komputer yang bersih**: laptop lain, atau komputer yang sama setelah Windows-nya diinstal ulang. Login ke Google dan siapkan kunci backup seperti di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) (bagian 11.1):

```powershell
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive keys set backup
```

### 6.1 Lihat dulu versi terbarunya

```powershell
.\jalantol.exe drive restore-drive --device studio --list
```

![Output restore-drive --list: delapan file, termasuk BACA-INI-UNTUK-MEMULIHKAN-FILE.txt 176 B dan ukuran file lain bertambah 0.5 kB; 8 files, 7.3 MB; 7 older versions left on Drive: --before DATE or a recovery kit restores those](images/2026-12-25-selamat-dari-ransomware/04-list-terbaru.png)

*Tanpa pilihan lain, `restore-drive` mengambil **versi terbaru** setiap file, dan versi terbaru itu sudah teracak. Petunjuknya terlihat: ada catatan tebusan, ukuran setiap file bertambah 0.5 kB, dan baris terakhir mengatakan ada **7 versi lama** yang tertinggal di Drive. Versi lama itulah yang kita mau.*

`--list` tidak mengunduh apa pun. Aman untuk dicoba berkali-kali.

### 6.2 Mundur ke sebelum serangan

Pakai `--before` dengan waktu **sebelum** serangan. Kamu bisa memberi tanggal saja, misalnya `--before 2026-12-25` (tengah malam waktu lokal), atau jam yang tepat dalam format RFC 3339, misalnya `--before 2026-12-25T02:25:13+07:00` (`+07:00` adalah WIB):

```powershell
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T02:25:13+07:00 --list
```

![Output restore-drive --before --list: tujuh file dengan ukuran asli (412.0 kB, 388.0 kB, 3.1 MB, 2.9 MB, 96.0 kB, 184.0 kB, 256.0 kB), tanpa catatan tebusan; 8 versions uploaded from 2026-12-25 02:25 on left out](images/2026-12-25-selamat-dari-ransomware/05-list-sebelum.png)

*Sekarang daftarnya bersih: tujuh file dengan ukuran asli, tanpa catatan tebusan. Baris terakhir menjelaskan bahwa **8 versi** yang di-upload sejak waktu itu (tujuh file teracak dan satu catatan) sengaja ditinggalkan.*

Tidak yakin jam berapa serangan terjadi? Mundur sedikit lebih jauh. Lebih baik kehilangan beberapa jam pekerjaan daripada memulihkan file teracak. Ulangi `--list` dengan waktu yang berbeda sampai daftarnya terlihat sehat.

### 6.3 Pulihkan

Ganti `--list` dengan folder tujuan yang **baru**:

```powershell
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T02:25:13+07:00 D:\Pulihan
```

![Output restore-drive --before D:\Pulihan: Restored and verified 7 of 7 files into D:\Pulihan; 8 versions uploaded from 2026-12-25 02:25 on left out](images/2026-12-25-selamat-dari-ransomware/06-restore-sebelum.png)

*`Restored and verified 7 of 7 files`: setiap file diunduh, didekripsi, dan dicocokkan dengan checksum yang dicatat saat upload. Folder `D:\Pulihan` harus belum ada; Jalantol tidak pernah menimpa folder yang sudah ada.*

Koneksi putus di tengah jalan? Jalankan perintah yang sama dengan `--resume`. File yang sudah terverifikasi dilewati.

> 🆕 **Diperbaiki di 0.8.4.** Saat membuat artikel ini, kami menemukan bug: kalau dua upload dimulai bersamaan, agent sebelum 0.8.4 kadang membuat folder yang sama dua kali di Drive, dan `restore-drive` hanya membaca salah satunya. Di simulasi tadi, daftar `--list` awalnya hanya menampilkan sebagian file. Sejak 0.8.4, folder tidak lagi dibuat ganda, dan `restore-drive` serta `fetch-kit` membaca **semua** salinan folder, termasuk yang dibuat versi lama. Kalau kamu pernah backup dengan versi lama, pakai `restore-drive` dari 0.8.4 atau lebih baru.

### 6.4 Punya recovery kit? Lebih baik lagi

Kalau kamu mengikuti [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) dan menyalakan **Keep a recovery kit on Drive**, kamu bisa memulihkan **snapshot tertentu** dengan nama dan struktur aslinya, termasuk file yang sempat dipindah:

```powershell
.\jalantol.exe drive fetch-kit --device studio .\jalantol-studio.jtkit
.\jalantol.exe drive unpack .\jalantol-studio.jtkit --summary
.\jalantol.exe drive restore-kit .\jalantol-studio.jtkit D:\Pulihan --snapshot 1
```

`unpack --summary` menampilkan daftar snapshot beserta tanggalnya, jadi kamu bisa memilih nomor snapshot terakhir sebelum serangan.

> ⚠️ **Kit terbaru dibuat setelah serangan?** Tidak masalah. Kit berisi katalog lengkap, termasuk snapshot-snapshot lama yang bersih. Yang penting kamu memilih `--snapshot` yang benar, bukan yang terbaru.

---

## 7. Buktikan file yang kembali adalah file yang lama

"Restored and verified" berarti file cocok dengan yang dulu di-upload. Tapi apakah yang di-upload waktu itu benar-benar file yang sehat? Kalau kamu punya salinan lain dari sebelum serangan, misalnya di hard disk eksternal, cocokkan hash-nya.

Salin fungsi kecil ini ke PowerShell:

```powershell
function Compare-Hash($Asli, $Pulih) {
  $asli = (Resolve-Path $Asli).Path.TrimEnd('\')
  $pulihan = Get-ChildItem $Pulih -Recurse -File
  Get-ChildItem $asli -Recurse -File | ForEach-Object {
    $rel = $_.FullName.Substring($asli.Length + 1)
    $p = $pulihan | Where-Object { $_.FullName.EndsWith("\$rel") } | Select-Object -First 1
    $sama = $p -and (Get-FileHash $_.FullName).Hash -eq (Get-FileHash $p.FullName).Hash
    [pscustomobject]@{ File = $rel; Sama = if ($sama) { 'ya' } else { 'TIDAK' } }
  } | Format-Table -AutoSize
}
```

Lalu jalankan dengan folder salinan lama dan folder pulihan:

```powershell
Compare-Hash D:\Arsip-Sebelum D:\Pulihan
```

![Output Compare-Hash: tujuh file (Kartu-Keluarga.pdf, KTP-scan.pdf, lebaran-01.jpg, lebaran-02.jpg, Anggaran-2027.xlsx, Laporan-Q3.docx, SPT-Tahunan-2025.pdf) semuanya Sama: ya](images/2026-12-25-selamat-dari-ransomware/07-cek-hash.png)

*Semua `ya`: setiap file pulihan identik byte per byte dengan file sebelum serangan.*

Tidak punya salinan lain? Cara paling sederhana: **buka beberapa file penting**. Foto tampil, PDF terbaca, dokumen Word terbuka tanpa error. Kalau satu file saja masih rusak, kemungkinan besar snapshot-nya terlalu baru. Ulangi dengan `--before` yang lebih awal ke folder baru.

---

## 8. Setelah pulih: bersihkan dulu, baru kembalikan

File sudah kembali, tapi **jangan buru-buru menyalinnya ke komputer lama**.

1. **Bersihkan komputer yang terinfeksi.** Cara yang paling aman adalah **instal ulang Windows**. Pemindaian antivirus bisa membantu, tetapi ransomware sering meninggalkan "pintu belakang" yang tidak terlihat.
2. **Ganti kata sandi penting dari komputer yang bersih**, terutama akun Google, email, dan perbankan. Ransomware modern sering mencuri kata sandi sebelum mengacak file.
3. **Cabut akses lama Jalantol ke Google**, lalu login ulang. Di [myaccount.google.com/permissions](https://myaccount.google.com/permissions), hapus akses aplikasi OAuth milikmu, lalu di komputer yang sudah bersih jalankan `.\jalantol.exe drive login ...` lagi. Token lama di komputer yang terinfeksi menjadi tidak berguna.
4. **Instal Jalantol dari sumber resmi**, bukan dari salinan di komputer yang terinfeksi. Lihat [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
5. **Baru salin file pulihan** ke tempat semula, lalu jalankan backup baru. Snapshot baru ini menjadi titik bersih berikutnya.
6. **Biarkan snapshot teracak tetap ada untuk sementara.** Setelah beberapa minggu dan kamu yakin semua aman, kamu boleh merapikan riwayat lewat **Storage → Review history**. Tidak ada keharusan; ukurannya biasanya kecil dibandingkan rasa aman.

---

## 9. Pencegahan: supaya serangan berikutnya tidak berbahaya

Kita tidak bisa menjamin ransomware tidak akan pernah masuk. Yang bisa kita jamin: **kalau masuk, kerugiannya kecil**. Ini daftar yang saya sarankan, dari yang paling penting.

### 9.1 Backup sesering pekerjaanmu berubah

Yang hilang dalam serangan adalah pekerjaan **sejak snapshot bersih terakhir**. Backup setiap malam berarti paling banyak kehilangan satu hari. Folder kerja yang aktif bisa dibackup lebih sering. Atur di tab **Schedules** (lihat bagian 6 di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md)).

### 9.2 Biarkan riwayat panjang

Ransomware tidak selalu langsung ketahuan. Ada yang mengacak pelan-pelan selama berminggu-minggu. Riwayat yang panjang memberimu titik bersih yang cukup jauh ke belakang. Saat merapikan lewat **Review history**, Jalantol memakai aturan bawaan **30 snapshot harian, 12 mingguan, 12 bulanan**, plus 3 versi terakhir per file. Kalau ragu, jangan merapikan sama sekali: Drive biasanya cukup lega.

### 9.3 Buktikan secara rutin bahwa restore berjalan

![Tab Recovery: Backup health 15 verified / 0 flagged versions; Last proven restore: just now; Recovery kit: just now, up to date, copy on Drive just now; Monthly test restore on; Recovery kit kept on Drive after new snapshots](images/2026-12-25-selamat-dari-ransomware/09-recovery-siap.png)

*Di tab **Recovery**, tiga baris ini yang ingin kamu lihat hijau: **Last proven restore** baru-baru ini, **Recovery kit** up to date dengan salinan di Drive, dan **Monthly test restore on**.*

- **Test restore** dan **Turn on monthly test restore**: Jalantol memulihkan contoh file sungguhan setiap bulan dan mencatat hasilnya. Restore yang belum pernah dicoba adalah restore yang belum tentu bisa.
- **Keep a recovery kit on Drive**: kit terbaru selalu menyusul ke Drive setelah snapshot baru.

### 9.4 Simpan satu salinan offline (aturan 3-2-1)

Aturan lama yang tetap berlaku: **3 salinan, di 2 media berbeda, 1 di luar rumah**. Google Drive sudah menjadi salinan "di luar rumah". Tambahkan satu **hard disk eksternal yang dicabut setelah dipakai**, misalnya sebulan sekali: salin folder penting dan recovery kit (`.jtkit`) ke sana, lalu **cabut**. Ransomware tidak bisa mengacak disk yang tidak tercolok.

### 9.5 Simpan kunci di luar komputer

Kunci backup dan kunci recovery juga harus selamat. Simpan di **password manager** atau dicetak di kertas dan disimpan di tempat aman, seperti di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) bagian 3. Kalau komputer harus diinstal ulang, vault Windows ikut hilang, tetapi salinan di password manager tidak.

### 9.6 Jangan beri tulis kalau tidak perlu

- **Share Jalantol read-only secara default.** Jalankan `jalantol serve` (atau `jalantol service install`) tanpa `--write` kecuali memang butuh upload dari perangkat lain.
- **Pakai `sync` satu arah** untuk sebagian besar keperluan (misalnya hasil training dari DGX Spark ke Windows). `--two-way` dan `--push` memberi kesempatan file teracak menyebar dua arah.
- **Bekerja dengan akun Windows standar**, bukan Administrator, untuk kegiatan sehari-hari. Banyak ransomware butuh hak admin untuk menghapus *shadow copy* Windows dan menyebar.

### 9.7 Lapisan dasar lainnya

- Nyalakan **Windows Security** (Microsoft Defender) dan **Controlled folder access** (Windows Security → Virus & threat protection → Ransomware protection). Fitur ini mencegah program yang tidak dikenal mengubah folder yang dilindungi. Kalau Jalantol perlu menulis ke folder itu, misalnya saat restore, Windows akan menanyakan izin.
- **Update Windows dan aplikasi** secara rutin. Banyak ransomware masuk lewat celah lama yang sebenarnya sudah ditambal.
- **Waspadai lampiran dan "crack"**. Pintu masuk ransomware yang paling sering adalah file yang kita buka sendiri: invoice palsu di email, installer bajakan, atau dokumen dengan makro.
- Nyalakan **verifikasi dua langkah** di akun Google.

---

## 10. Jujur soal batasnya

Backup berversi adalah pertahanan yang kuat, tapi bukan sihir. Ini batasnya:

- **Ransomware yang menyamar sebagai kamu.** Program jahat yang berjalan dengan akun Windows-mu bisa memakai apa saja yang bisa kamu pakai, termasuk akses Jalantol ke Google Drive. Jalantol hanya meminta izin `drive.file`: ia hanya bisa melihat dan mengubah **file yang dibuatnya sendiri**, bukan seluruh Drive-mu. Tetapi file-file itu justru backup-mu. Secara teori, malware yang ditulis khusus untuk itu bisa memindahkannya ke Trash. Karena itu:
  - **Trash Google Drive menyimpan file selama 30 hari.** Kalau terjadi, pulihkan dari Trash sebelum batas itu.
  - **Salinan offline** ([bagian 9.4](#94-simpan-satu-salinan-offline-aturan-3-2-1)) tidak bisa disentuh sama sekali.
  - Setelah serangan, **cabut akses** Jalantol ke Google ([bagian 8](#8-setelah-pulih-bersihkan-dulu-baru-kembalikan)).
- **Pekerjaan sejak backup bersih terakhir hilang.** Jadwal yang lebih sering memperkecil jendela ini, tetapi tidak menghilangkannya.
- **Enkripsi Jalantol melindungi kerahasiaan, bukan keberadaan.** Backup terenkripsi tidak bisa dibaca Google atau siapa pun tanpa kuncimu. Itu melindungimu dari ransomware yang **mengancam menyebarkan data**, selama kuncinya tidak ikut dicuri dari komputer. Enkripsi tidak mencegah file dihapus.
- **Jalantol tidak mendeteksi ransomware untukmu.** Ia tidak memblokir atau menghentikan backup secara otomatis saat semua file berubah. Tanda-tandanya terlihat (Compare, lonjakan Daily budget), tetapi kamu yang harus melihatnya. Biasakan melirik Compare sesekali.

---

## 11. Troubleshooting dan FAQ

**`--list` masih menampilkan file teracak meskipun sudah memakai `--before`.**
Waktunya kurang awal, atau zona waktunya salah. Waktu tanpa zona, seperti `--before 2026-12-25T02:25:13`, ditolak dengan pesan `give a date like 2026-12-20, or a time like 2026-12-20T08:00:00+07:00`. Pakai tanggal saja (`--before 2026-12-24`) untuk mundur ke tengah malam waktu lokal, lalu maju pelan-pelan.

**`--list` hanya menampilkan sebagian file.**
Pastikan memakai Jalantol 0.8.4 atau lebih baru (`.\jalantol.exe --version`). Versi sebelumnya bisa melewatkan file di folder yang terbuat ganda di Drive (lihat catatan di [bagian 6.3](#63-pulihkan)).

**`choose a new output folder, or add --resume to continue an earlier restore into it`.**
`restore-drive` dan restore dari dashboard selalu menulis ke folder **baru**. Pilih nama folder yang belum ada, misalnya `D:\Pulihan-2`. `--resume` hanya untuk melanjutkan restore yang sama yang tadi terputus.

**Sebagian file `Failed:`.**
Biasanya kuncinya salah: file dari perangkat dengan kunci backup berbeda. File lain tetap dipulihkan. Periksa kunci dengan `.\jalantol.exe drive keys status`.

**Ransomware mengganti nama file (`.locked`, `.encrypted`).**
Tidak masalah. Nama asli ada di snapshot lama. `--before` mengabaikan file bernama baru karena di-upload setelah serangan. Di dashboard, file bernama baru muncul sebagai `Added` dan yang asli sebagai `Removed` saat Compare.

**Saya sudah terlanjur merapikan riwayat lewat Review history.**
Cek **Trash** Google Drive. Objek yang dihapus Jalantol masuk ke sana dan bertahan 30 hari. Kembalikan objeknya (Restore di Trash), lalu jalankan `restore-drive` lagi.

**Apakah membayar tebusan pilihan yang masuk akal?**
Kalau backup-mu sehat, tidak perlu. Membayar tidak menjamin kunci dikirim, dan pelaku tahu kamu mau membayar. Kalau menyangkut data orang lain (data pelanggan, data karyawan), konsultasikan dengan tim IT atau ahli hukum.

---

## 12. Contekan

```powershell
# 0. Kena serangan: putuskan jaringan, Pause all di dashboard, jangan hapus apa pun di Drive.
#    Hentikan sinkronisasi terjadwal dari perangkat itu:
.\jalantol.exe schedules
.\jalantol.exe sync <alamat> "<folder>" --unschedule

# 1. Dashboard: Backups -> Compare (cari snapshot terakhir yang bersih) -> Restore folder

# 2. Terminal, dari komputer yang bersih:
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive keys set backup
.\jalantol.exe drive restore-drive --device studio --list
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T02:25:13+07:00 --list
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T02:25:13+07:00 D:\Pulihan
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T02:25:13+07:00 --resume D:\Pulihan

# 3. Dengan recovery kit: pilih snapshot sebelum serangan
.\jalantol.exe drive fetch-kit --device studio .\jalantol-studio.jtkit
.\jalantol.exe drive unpack .\jalantol-studio.jtkit --summary
.\jalantol.exe drive restore-kit .\jalantol-studio.jtkit D:\Pulihan --snapshot 1

# 4. Bukti: Compare-Hash dari bagian 7
Compare-Hash D:\Arsip-Sebelum D:\Pulihan

# 5. Pencegahan: Recovery -> Test restore, Turn on monthly test restore, Keep a recovery kit on Drive
#    + hard disk eksternal yang dicabut + kunci di password manager
```

---

Ransomware menakutkan karena membuat kita merasa tidak punya pilihan. Backup berversi yang sudah pernah diuji mengembalikan pilihan itu: alih-alih membayar, kamu cukup memilih snapshot kemarin. Luangkan 15 menit hari ini untuk memeriksa tab **Recovery**, menyalakan test restore bulanan, dan menyiapkan satu hard disk offline. Semoga kamu tidak pernah butuh artikel ini. Kalau ada langkah yang membingungkan, kabari kami supaya panduan ini bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.4. "Ransomware" di artikel ini adalah simulasi yang tidak berbahaya: skrip yang mengganti isi file di folder uji dengan data acak dan menulis catatan tebusan palsu. Tidak ada program jahat sungguhan yang dijalankan. Screenshot dashboard diambil dari dashboard asli Jalantol (agent, katalog terenkripsi, dan halaman web yang sama) yang dijalankan di lingkungan uji repository dengan **server Google Drive simulasi**, sehingga nama perangkat `studio`, isi folder, angka kapasitas, dan waktunya adalah data demo. Semua langkah benar-benar dijalankan: backup bersih, serangan simulasi, backup kedua, Compare, dialog Restore folder, test restore, dan recovery kit di Drive. Screenshot PowerShell berisi output asli build Windows Jalantol: `drive restore-drive` (`--list`, `--before`, dan restore sungguhan) dijalankan terhadap server Drive simulasi yang sama, dan `Compare-Hash` membandingkan file pulihan dengan salinan yang disimpan sebelum serangan. Di screenshot, folder ditampilkan sebagai `D:\Dokumen Penting` dan `D:\Pulihan`. Di komputer sungguhan, menyimpan kunci dan beberapa tindakan lain meminta konfirmasi Windows Hello, yang tidak muncul di lingkungan uji. Kunci di lingkungan uji hanya contoh.*
