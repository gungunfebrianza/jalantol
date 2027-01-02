---
title: "Selamat dari Ransomware: Mencegah, Menyadari, dan Memulihkan File dari Backup Google Drive"
date: 2026-12-25 02:30
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (bagian 🆕 untuk tampilan Desktop Sync terbaru di main, bagian 🔐 untuk versi setelah 0.8.7)
tags: [tutorial, ransomware, keamanan, google-drive, backup, restore, windows, pemula]
---

# Selamat dari Ransomware

Halo lagi, teman-teman komunitas! 👋

Bayangkan pagi ini kamu membuka folder **Dokumen Penting**, lalu tidak ada satu file pun yang bisa dibuka. Foto Lebaran tidak muncul, PDF KTP rusak, laporan kantor berisi huruf acak. Di folder yang sama ada file baru berjudul **BACA-INI-UNTUK-MEMULIHKAN-FILE.txt**, isinya meminta tebusan dalam 72 jam.

Itulah **ransomware**: program jahat yang mengacak (mengenkripsi) file-mu, lalu meminta uang untuk kuncinya. Membayar tebusan tidak menjamin file kembali, dan membuatmu jadi target berikutnya. Jalan keluar yang paling bisa diandalkan adalah **backup yang bersih, yang tidak ikut teracak**.

Di [artikel backup Google Drive](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) kita sudah memasang backup terenkripsi, jadwal, uji restore, dan recovery kit. Artikel ini melanjutkannya dengan skenario yang lebih kejam: **laptopnya tidak hilang, tapi isinya diacak tepat sebelum jadwal backup malam**.

Yang akan kita bahas:

- Kenapa backup biasa bisa ikut "tertular", dan kenapa backup berversi Jalantol tidak (lengkap dengan diagram alurnya).
- Bagaimana **Ransomware Guard** di Jalantol **menahan** backup yang terlihat seperti hasil ransomware, 4 aturan deteksinya, dan kode keluar untuk monitoring.
- Pohon keputusan tanggap darurat: apa yang harus dilakukan pertama kali, apa yang **jangan**, dan jalur pemulihan mana yang cocok dengan kondisimu.
- Kalau backup teracak sudah terlanjur masuk: memulihkan dari **snapshot sebelum serangan**, lewat dashboard, lewat **Recovery Kit** (Aplikasi Desktop maupun terminal), dan lewat `restore-drive` tanpa katalog.
- **Membuktikan** bahwa file yang kembali benar-benar file yang lama, dengan satu perintah.
- Pencegahan berlapis (3-2-1): mulai dari rem `--max-change` & `.jalantol-trash` di sinkronisasi hingga jebakan token Google 7 hari.

Semua screenshot di artikel ini **asli**: serangan simulasi, backup, peringatan, rem `--max-change`, pemulihan `.jalantol-trash`, dan restore yang benar-benar dijalankan. Di bagian akhir saya jelaskan bagaimana semua screenshot-nya dibuat.

> 🔐 **Diperbarui 2 Januari 2027.** Di versi **setelah 0.8.7** (belum dirilis saat catatan ini ditulis), **Upload anyway** meminta konfirmasi Windows Hello, Touch ID, atau password akunmu. Jadi, program jahat yang berjalan dengan akunmu tidak bisa diam-diam menekan tombol itu sendiri. Penjelasannya ada di [bagian 3](#3-jalantol-menahan-backup-malam-itu), ditandai 🔐. Di 0.8.7 dan sebelumnya, tombol itu langsung bekerja tanpa konfirmasi.

> ⚠️ **Artikel ini bukan pengganti antivirus atau tim keamanan.** Kalau komputer kantor yang kena, laporkan dulu ke tim IT sebelum melakukan apa pun. Mereka mungkin perlu menyimpan bukti.

---

## Daftar isi

1. [Kenapa backup bisa ikut tertular](#1-kenapa-backup-bisa-ikut-tertular)
2. [Simulasi: folder yang diacak](#2-simulasi-folder-yang-diacak)
3. [Jalantol menahan backup malam itu](#3-jalantol-menahan-backup-malam-itu)
4. [Langkah pertama: hentikan, jangan panik](#4-langkah-pertama-hentikan-jangan-panik)
5. [Kalau backup teracak sudah terlanjur masuk](#5-kalau-backup-teracak-sudah-terlanjur-masuk)
6. [Pulihkan lewat dashboard: restore snapshot lama](#6-pulihkan-lewat-dashboard-restore-snapshot-lama)
7. [Pulihkan lewat terminal](#7-pulihkan-lewat-terminal)
8. [Buktikan file yang kembali adalah file yang lama](#8-buktikan-file-yang-kembali-adalah-file-yang-lama)
9. [Setelah pulih: bersihkan dulu, baru kembalikan](#9-setelah-pulih-bersihkan-dulu-baru-kembalikan)
10. [Pencegahan: supaya serangan berikutnya tidak berbahaya](#10-pencegahan-supaya-serangan-berikutnya-tidak-berbahaya)
11. [Jujur soal batasnya](#11-jujur-soal-batasnya)
12. [Troubleshooting dan FAQ](#12-troubleshooting-dan-faq)
13. [Contekan](#13-contekan)

---

## 1. Kenapa backup bisa ikut tertular

Ada dua jenis "backup" yang sering tertukar:

| Jenis | Cara kerja | Saat file diacak ransomware |
|---|---|---|
| **Sinkronisasi** (folder sync biasa) | Isi tujuan selalu disamakan dengan isi sumber | File teracak **menimpa** salinan yang bagus. Dalam hitungan menit, salinanmu ikut rusak. |
| **Backup berversi** (Jalantol ke Google Drive) | Setiap perubahan disimpan sebagai **versi baru**, versi lama tetap ada | File teracak menjadi versi terbaru, tetapi **versi sebelum serangan masih utuh** di Drive. |

Jalantol termasuk jenis kedua. Saat sebuah file berubah, Jalantol meng-upload **objek baru di samping objek lama**, tidak menimpanya. Setiap backup dicatat sebagai **snapshot** bertanggal. Jadi pertanyaan setelah serangan bukan "masih ada salinan atau tidak?", tetapi "**snapshot mana yang terakhir masih bersih?**"

```mermaid
flowchart LR
    subgraph S1["Sinkronisasi Biasa (Tanpa Versi)"]
        direction LR
        A1["Laptop Terinfeksi<br/>file teracak"] -- "Timpa langsung" --> B1["Salinan Tujuan<br/>ikut teracak ❌"]
    end

    subgraph S2["Backup Berversi Jalantol + Ransomware Guard"]
        direction LR
        A2["Laptop Terinfeksi<br/>file teracak"] --> G["Ransomware Guard<br/>cek pola & header"]
        G -- "Mencurigakan" --> H["Upload DITAHAN 🛑<br/>Snapshot #1 tetap terbaru"]
        G -- "Jika dipaksa<br/>Upload anyway" --> B2["Google Drive<br/>Snapshot #1 (bersih) ✅<br/>Snapshot #2 (teracak) ⚠️"]
    end
```

Ada tiga hal yang membuat ini bisa diandalkan:

- **Riwayat backup tidak dirapikan tanpa persetujuanmu.** Merapikan riwayat (snapshot dan versi lama) selalu lewat tombol **Review history** di tab **Storage**: Jalantol menunjukkan dulu apa yang akan dihapus, dan baru dikerjakan setelah kamu setuju. Objek di Drive yang sudah tidak dipakai pun baru dipindah ke **Trash** Google Drive (bukan dihapus permanen) setelah kamu meninjaunya lewat **Review Drive Trash**, paling cepat 24 jam kemudian. Hanya ada dua hal yang Jalantol buang sendiri, dan keduanya bukan versi file-mu: salinan yang **rusak saat upload** (dibuang lalu di-upload ulang dari file aslinya), dan **recovery kit lama** di Drive (Jalantol menyimpan dua kit terbaru; setiap kit berisi katalog lengkap dengan **semua** snapshot, jadi kit yang dibuang tidak membawa snapshot apa pun bersamanya).
- **Ransomware mengacak file di laptop, bukan riwayat di Drive.** Ransomware biasa menyerang file yang bisa ia lihat di disk. Versi lama di Drive tidak ada di disk laptopmu.
- **Sejak 0.8.5, Jalantol curiga pada perubahan yang terlihat seperti ransomware** dan menahan upload-nya. Ini yang akan kita lihat di [bagian 3](#3-jalantol-menahan-backup-malam-itu).

> 💡 Ada pengecualian yang perlu kamu tahu: jenis ransomware tertentu juga mencari akses ke akun cloud. Kita bahas dengan jujur di [bagian 11](#11-jujur-soal-batasnya), termasuk apa yang Jalantol lakukan kalau backup-mu dibuang dari luar.

---

## 2. Simulasi: folder yang diacak

Untuk artikel ini saya menyiapkan folder **D:\Dokumen Penting** berisi tujuh dokumen dan foto, mem-backup-nya sekali, lalu memasang jadwal **Every day** jam 01:00 di dialog **New upload** (bagian 6 di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md)).

Lalu saya menjalankan "ransomware" yang **tidak berbahaya**: sebuah skrip yang mengganti isi setiap file di folder uji dengan data acak, lalu meninggalkan catatan tebusan palsu. Hasilnya mirip dengan serangan sungguhan:

![Isi folder D:\Dokumen Penting setelah diacak: tujuh file dengan ukuran sedikit berubah dan waktu ubah yang sama, ditambah BACA-INI-UNTUK-MEMULIHKAN-FILE.txt berisi permintaan tebusan](images/2026-12-25-selamat-dari-ransomware/01-file-teracak.png)

*Perhatikan tiga hal. Semua file berubah **pada detik yang sama** (kolom `LastWriteTime`). Ukurannya sedikit bertambah. Dan ada satu file catatan baru. Pola "semua berubah sekaligus" inilah ciri khas ransomware.*

Kalau dibuka dengan editor hex, isi `Laporan-Q3.docx` tidak lagi dimulai dengan `50 4B` (tanda file Office yang sehat), melainkan byte acak. Word akan menolak membukanya. Tanda seperti ini juga yang dicari Jalantol.

Skenario terburuknya: **jadwal backup malam berjalan beberapa menit kemudian**. Ini sangat mungkin terjadi di dunia nyata, karena ransomware sering bekerja diam-diam di malam hari, tepat sebelum jadwal backup. Backup sinkronisasi biasa akan dengan patuh meng-upload file teracak itu.

---

## 3. Jalantol menahan backup malam itu

Sebelum meng-upload, Jalantol membandingkan folder dengan backup terakhir. Upload **ditahan** kalau salah satu dari ini terjadi:

- **Separuh atau lebih file** dari backup terakhir (minimal 5 file) berubah atau berganti nama **dalam satu kali jalan**. Pekerjaan sehari-hari jarang mengubah separuh isi folder sekaligus; ransomware selalu begitu. (Penghapusan biasa tanpa penambahan file tidak perlu ditahan karena backup Drive bersifat append-only — versi lama tetap aman di Drive.)
- **Separuh atau lebih file berubah dalam sehari**, di folder berisi minimal 20 file. Ini untuk ransomware yang sabar, yang mengacak sedikit demi sedikit setiap kali backup berjalan supaya tidak terlihat.
- **Tiga file atau lebih tidak lagi cocok dengan jenisnya.** PDF yang tidak dimulai dengan `%PDF`, JPG tanpa tanda JPEG, DOCX atau XLSX yang bukan lagi arsip ZIP, dan seterusnya. Jalantol hanya membaca 16 byte pertama dari file yang berubah, jadi pemeriksaan ini tidak memperlambat backup. File yang jenisnya tidak punya tanda seperti itu (`.csv`, `.txt`, file model `.safetensors`) diperiksa dari 4 KiB pertamanya: kalau isinya **seacak data terenkripsi**, file itu ikut dihitung. Jenis yang memang selalu terlihat acak (ZIP, video, file yang sudah terenkripsi) tidak diperiksa dengan cara ini. File yang berubah jenis ini dijumlahkan selama seminggu, jadi satu file per malam pun akhirnya ketahuan.
- **Catatan tebusan yang sama muncul di tiga folder**, misalnya `HOW_TO_DECRYPT.txt` atau `_readme.txt` yang baru ada di banyak folder sekaligus.

```mermaid
flowchart TD
    START["Jadwal / Upload Manual Dimulai"] --> C1{"≥ 50% file berubah/rename<br/>dalam 1 run? (min. 5 file)"}
    C1 -- "Ya" --> HOLD
    C1 -- "Tidak" --> C2{"≥ 50% file berubah<br/>dalam 24 jam? (min. 20 file)"}
    C2 -- "Ya" --> HOLD
    C2 -- "Tidak" --> C3{"≥ 3 file dalam 7 hari<br/>rusak magic-byte / entropi 4 KiB?"}
    C3 -- "Ya" --> HOLD
    C3 -- "Tidak" --> C4{"Catatan tebusan identik<br/>muncul di ≥ 3 folder?"}
    C4 -- "Ya" --> HOLD["🛑 TAHAN UPLOAD (Hold)<br/>0 byte dikirim · Snapshot lama utuh<br/>Notifikasi + Alerts + exit code 6"]
    C4 -- "Tidak" --> OK["✅ Lanjutkan Upload<br/>Buat snapshot baru terenkripsi"]
```

Perubahan yang wajar tidak ditahan: mengedit satu-dua dokumen, menambah foto baru, atau menghapus beberapa file lama. File yang kembali ke isi yang pernah di-backup (misalnya kamu membatalkan perubahan) juga tidak dihitung.

Malam itu, jadwal 01:00 berjalan, dan inilah yang terlihat di tab **Schedules**:

![Tab Schedules: jadwal Entire source studio / Archive daily@01:00 dengan pesan Upload of Archive held: 7 of the 7 files in the last backup changed or were renamed at once; 7 files no longer look like their type, as ransomware does, beserta contoh nama file, The last backup is unchanged; tombol Upload anyway, Run now dan Remove](images/2026-12-25-selamat-dari-ransomware/02-jadwal-ditahan.png)

*"**Upload of Archive held**: 7 of the 7 files in the last backup changed or were renamed at once; 7 files no longer look like their type, as ransomware does." Tidak ada satu byte pun yang di-upload. **The last backup is unchanged**: snapshot bersih kemarin tetap menjadi snapshot terbaru. Selama ditahan, baris jadwal ini punya tombol **Upload anyway** sendiri.*

Peringatan yang sama muncul paling atas di tab **Overview**, dan dihitung di tombol **Alerts** di kanan atas:

![Tab Overview: kartu kuning Upload held · studio / Archive dengan penjelasan, contoh file yang perlu dibuka, dan tombol Upload anyway serta Compare snapshots; tombol Alerts · 1 di kanan atas](images/2026-12-25-selamat-dari-ransomware/03-peringatan-overview.png)

*Kartu **Upload held** menyebutkan beberapa contoh file. Saran Jalantol: **buka beberapa file itu**. Kalau rusak, biarkan tetap ditahan dan pulihkan snapshot terakhir. Kalau perubahannya memang ulahmu sendiri, pilih **Upload anyway**.*

Kamu tidak perlu sedang membuka dashboard untuk tahu. Saat sebuah upload ditahan, Jalantol memunculkan **notifikasi desktop** (di Windows, balon di pojok kanan bawah). Di komputer tanpa layar, misalnya DGX Spark yang diakses lewat SSH, ada dua perintah:

```bash
./jalantol drive status --device spark --check                 # kode keluar 6 kalau ada yang perlu dilihat
./jalantol drive status --device spark --check --max-age 48h   # 🆕 juga keluar 6 kalau backup macet > 48 jam
./jalantol drive status --device spark --json                  # 🆕 output JSON untuk sistem monitoring
./jalantol drive holds --device spark                          # upload mana yang ditahan, dan kenapa
```

`drive status --check` cocok dipasang di cron atau sistem monitoring: kode keluar 6 berarti ada upload yang ditahan, backup yang dibuang dari luar Jalantol, atau versi yang gagal diperiksa.

Ringkasan **kode keluar (exit code)** Jalantol yang paling penting untuk monitoring atau skrip otomatis:

| Perintah | Kode keluar | Artinya |
|---|---|---|
| Semua perintah | `0` | Normal, tidak ada masalah |
| `jalantol sync --max-change N` | `5` | Sinkronisasi **berhenti sebelum menulis apa pun** karena perubahan melebihi batas `--max-change` |
| `jalantol drive status --check` | `6` | Ada yang perlu diperiksa: upload ditahan (**Upload held**), salinan Drive dipindah ke Trash dari luar, atau versi gagal verifikasi |
| `jalantol sync --two-way` | `7` | Ada konflik dua sisi yang perlu dipilih (`--keep-local` / `--keep-remote`) |

Beberapa hal penting tentang penahanan ini:

- **Penahanan bertahan.** Jadwal berikutnya akan ditahan lagi selama folder masih terlihat seperti tadi. Kalau kamu sedang liburan seminggu, tujuh malam backup tidak akan menumpuk snapshot teracak.
- **Upload anyway hanya sekali.** Tombol itu meloloskan **satu** upload berikutnya dari folder itu, dalam satu jam. Setelah itu penjaganya aktif lagi. Dari terminal, `drive holds --device NAMA --allow Archive` melakukan hal yang sama.
- **🔐 Upload anyway meminta konfirmasimu (setelah 0.8.7).** Jendela Windows Hello, Touch ID, atau password muncul di komputer yang menjalankan dashboard, dan menyebutkan apa yang kamu setujui. Kalau kamu menolak atau tidak menjawab, upload tetap ditahan. Mengubah penjaga sebuah folder ke **Off** juga meminta konfirmasi, begitu pula `drive holds --allow` di terminal. **Kalau jendela ini muncul padahal kamu tidak menekan apa pun, tolak**, lalu ikuti [bagian 4](#4-langkah-pertama-hentikan-jangan-panik).
- **🔐 Pengecualian untuk server tanpa layar.** Di Linux dan macOS, kalau akunmu tidak sedang login di layar komputer itu (misalnya DGX Spark yang hanya diakses lewat SSH), tidak ada yang bisa ditanya. `drive holds --allow` di sana tetap bekerja tanpa konfirmasi, dan log mencatatnya.
- **Ada kalanya peringatan ini salah.** Misalnya kamu baru mengonversi semua foto ke format lain, atau memakai aplikasi yang menyimpan ulang semua file sekaligus. Buka beberapa file, dan kalau semuanya baik, **Upload anyway** aman.

> 💡 **Kenapa bukan dihentikan selamanya?** Karena keputusan "ini serangan atau bukan" ada di tanganmu. Jalantol tidak bisa membuka foto dan melihat apakah wajah keluargamu masih ada. Yang bisa ia jamin: tidak ada snapshot teracak yang diam-diam menggeser snapshot bersihmu.

---

## 4. Langkah pertama: hentikan, jangan panik

Melihat kartu **Upload held** dan file-file yang benar-benar tidak bisa dibuka? Urutannya penting. Kerjakan dari atas:

1. **Putuskan komputer dari jaringan.** Cabut kabel LAN dan matikan Wi-Fi. Ini menghentikan ransomware menyebar ke komputer lain dan mengirim data ke luar.
2. **Jangan klik Upload anyway.** Biarkan upload-nya tetap ditahan.
3. **Hentikan upload lain.** Di dashboard, buka **Transfers** lalu klik **Pause all**. Kalau dashboard tidak bisa dibuka, cukup matikan komputernya. Folder lain yang belum ditahan, misalnya folder dengan sedikit file, sebaiknya tidak sempat di-backup dari komputer yang terinfeksi.
4. **Jangan menghapus apa pun di Drive.** Jangan merapikan riwayat (**Review history**), jangan mengosongkan Trash Google Drive. Riwayat itu justru penyelamatmu.
5. **Jangan memulihkan ke komputer yang masih terinfeksi.** Ransomware yang masih berjalan akan mengacak file pulihanmu juga. Pulihkan dari komputer lain yang bersih, atau setelah komputer ini dibersihkan (lihat [bagian 9](#9-setelah-pulih-bersihkan-dulu-baru-kembalikan)).
6. **Catat kira-kira kapan serangan terjadi.** Waktu ubah file yang teracak (kolom `LastWriteTime` di screenshot tadi) memberi petunjuk. Kalau nanti perlu, `restore-drive --timeline` di [bagian 7](#7-pulihkan-lewat-terminal) menunjukkannya juga.

Alur keputusan cepat dari detik pertama sadar terkena sampai memilih metode pemulihan:

```mermaid
flowchart TD
    A["🚨 Sadar File Teracak / Kartu Upload Held"] --> B["1. Putuskan Wi-Fi & Kabel LAN<br/>2. JANGAN klik Upload anyway<br/>3. Pause all & matikan jadwal sync"]
    B --> C{"Apakah PC ini masih<br/>terinfeksi?"}
    C -- "Ya" --> D["Pindah ke PC bersih<br/>atau instal ulang Windows dulu"]
    C -- "Sudah bersih /<br/>pakai PC lain" --> E{"Katalog & dashboard<br/>Jalantol masih ada?"}
    D --> F{"Punya Recovery Kit (.jtkit)<br/>lokal atau di Drive?"}
    E -- "Ya" --> R1["✅ Jalur 1: Dashboard<br/>Backups → Compare → Restore folder<br/>(Bagian 6)"]
    E -- "Tidak" --> F
    F -- "Ya" --> R2["✅ Jalur 2: Recovery Kit<br/>Aplikasi Desktop / CLI restore-kit<br/>Pilih --snapshot sebelum serangan<br/>(Bagian 7.4)"]
    F -- "Tidak" --> R3["✅ Jalur 3: Tanpa Katalog<br/>restore-drive --timeline<br/>lalu --before WAKTU<br/>(Bagian 7.1–7.3)"]
```

> ⚠️ **Hati-hati dengan sinkronisasi antar perangkat.** Kalau kamu memakai `jalantol sync --replace` atau `--two-way` (misalnya dari artikel [DGX Spark ke Windows](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md)), hentikan jadwalnya dulu dengan `jalantol sync ... --unschedule`, atau `jalantol schedules` untuk melihat daftarnya. Sinkronisasi menyamakan isi kedua sisi; dari perangkat yang terinfeksi, ia bisa menyebarkan file teracak ke perangkat yang sehat. Sejak 0.8.5, `sync --max-change 30` menghentikan sinkronisasi **sebelum menulis apa pun** kalau ia akan menimpa lebih dari 30% file di sisi tujuan (lihat [bagian 10.6](#106-jangan-beri-tulis-kalau-tidak-perlu)). Share Jalantol **read-only** secara default (tanpa `--write`), jadi perangkat lain tidak bisa menulis ke share-mu. Pertahankan begitu kecuali benar-benar perlu.

---

## 5. Kalau backup teracak sudah terlanjur masuk

Penjaga tadi bekerja untuk backup **sesudah** serangan. Tapi ada beberapa cara backup teracak tetap masuk:

- Seseorang menekan **Upload anyway** tanpa membuka filenya.
- Serangannya terjadi saat kamu memakai versi Jalantol sebelum 0.8.5.
- Ransomware-nya mengacak pelan-pelan, beberapa file setiap malam, sehingga tidak pernah menyentuh separuh folder sekaligus (lihat [bagian 11](#11-jujur-soal-batasnya)).

Upload manual pun mendapat peringatan yang sama, **sebelum** apa pun masuk antrean. Di dialog **New upload**, pratinjaunya diawali dengan **Careful:** dan tombolnya berubah dari **Queue upload** menjadi **Upload anyway**:

![Dialog New upload untuk studio / Archive: pratinjau berwarna kuning Careful: 7 of the 7 files in the last backup changed or were renamed at once; 7 files no longer look like their type, as ransomware does, dengan contoh file dan saran membuka beberapa file](images/2026-12-25-selamat-dari-ransomware/04-pratinjau-peringatan.png)

*Kotak kuning ini sulit dilewatkan, tetapi tetap bisa diabaikan. Untuk melanjutkan cerita, anggap saja di simulasi ini seseorang menekan **Upload anyway** tanpa membaca.*

Sekarang tab **Backups** berisi dua snapshot: **#1** dari sebelum serangan dan **#2** yang teracak.

![Tab Backups di dashboard Jalantol: snapshot #2 studio / Entire source dengan 8 file, dan snapshot #1 dengan 7 file, masing-masing dengan tombol Restore folder dan Compare](images/2026-12-25-selamat-dari-ransomware/05-dua-snapshot.png)

*Snapshot #2 berisi **8 file**, satu lebih banyak dari #1. File tambahannya adalah catatan tebusan.*

Klik **Compare** pada snapshot #1 dan bandingkan dengan #2:

![Dialog Compare snapshots: tujuh baris Changed (KTP-scan.pdf, Kartu-Keluarga.pdf, lebaran-01.jpg, lebaran-02.jpg, Anggaran-2027.xlsx, Laporan-Q3.docx, SPT-Tahunan-2025.pdf) dan satu baris Added BACA-INI-UNTUK-MEMULIHKAN-FILE.txt](images/2026-12-25-selamat-dari-ransomware/06-bandingkan-semua-berubah.png)

*Normalnya, dalam satu malam hanya satu-dua file yang berubah: laporan yang sedang kamu kerjakan, misalnya. Di sini **semua** file berubah, termasuk scan KTP dan foto Lebaran yang tidak pernah kamu sentuh berbulan-bulan, ditambah satu file teks baru. Itu alarm.*

Tanda lain yang patut dicurigai:

- **Daily budget** di panel kanan tiba-tiba melonjak, karena seluruh isi folder di-upload ulang.
- File dengan **ekstensi aneh** muncul di Compare sebagai `Added`, sementara file aslinya muncul sebagai `Removed`. Banyak ransomware mengganti nama `laporan.docx` menjadi `laporan.docx.locked` atau serupa, lalu menghapus yang asli. Dua-duanya tetap aman: file asli ada di snapshot lama. (Penjaga Jalantol menghitung penggantian nama seperti ini sebagai perubahan juga.)
- File catatan dengan nama seperti `README`, `DECRYPT`, `RESTORE`, atau `BACA-INI` muncul di banyak folder sekaligus.

Snapshot teracak tidak merusak apa pun: snapshot #1 masih utuh. Kita tinggal memulihkannya. Sebelum mulai, tabel ini membantumu memilih jalur pemulihan yang paling pas:

| Jalur pemulihan | Kapan dipakai | Yang dibutuhkan | Kelebihan |
|---|---|---|---|
| **Dashboard → Restore folder** ([Bagian 6](#6-pulihkan-lewat-dashboard-restore-snapshot-lama)) | Katalog lokal masih utuh dan dashboard bisa diakses dengan aman | Login dashboard + kunci backup (jika terenkripsi) | Paling cepat, tinggal klik **Compare** lalu **Restore folder** |
| **Recovery Kit `.jtkit`** ([Bagian 7.4](#74-punya-recovery-kit-lebih-baik-lagi)) | Laptop diinstal ulang / pindah ke PC baru, kit tersimpan di Drive atau HDD offline | Akun Google + kunci recovery + kunci backup (jika terenkripsi) | Bisa lewat **Aplikasi Desktop (tanpa terminal)** maupun CLI; struktur & nomor snapshot persis seperti aslinya |
| **CLI `restore-drive`** ([Bagian 7.1–7.3](#7-pulihkan-lewat-terminal)) | Katalog hilang **dan** tidak punya recovery kit sama sekali | Akun Google + kunci backup (jika terenkripsi) | Membaca langsung dari folder Drive; `--timeline` otomatis menandai run yang mencurigakan |

---

## 6. Pulihkan lewat dashboard: restore snapshot lama

Cara paling mudah, kalau katalog Jalantol di komputer itu masih utuh dan kamu bisa membuka dashboard dari komputer yang bersih.

Di tab **Backups**, klik **Restore folder** pada snapshot **#1**, snapshot terakhir sebelum serangan:

![Dialog Restore folder: Download verified copies into a new restore directory. An encrypted backup requires the same backup key on the destination. Pilihan Destination: studio, tombol Restore](images/2026-12-25-selamat-dari-ransomware/10-restore-snapshot-lama.png)

*Pilih perangkat tujuan, lalu **Restore**. Jalantol selalu memulihkan ke **folder baru**, tidak pernah menimpa folder yang teracak. Setiap file diunduh, didekripsi, dan diperiksa checksum-nya sebelum disimpan.*

Beberapa catatan:

- **Pilih snapshot yang benar.** Kalau kamu ragu, pakai **Compare** antara snapshot-snapshot sebelum serangan. Snapshot yang bersih tidak menunjukkan pola "semua berubah".
- **Pekerjaan di antara snapshot bersih dan serangan bisa hilang.** Kalau kamu sempat mengedit laporan sore hari dan serangan terjadi malam harinya, versi sore itu ikut teracak kalau belum ter-backup. Itu sebabnya jadwal backup yang sering itu penting (lihat [bagian 10](#10-pencegahan-supaya-serangan-berikutnya-tidak-berbahaya)).
- **Backup terenkripsi butuh kunci backup.** Perangkat tujuan harus punya kunci backup yang sama. Lihat bagian 4 di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md).

---

## 7. Pulihkan lewat terminal

Bagaimana kalau komputer yang terinfeksi harus diinstal ulang, katalognya ikut hilang, dan kamu tidak sempat menyimpan recovery kit? Masih bisa. `jalantol drive restore-drive` membaca file langsung dari folder **Jalantol / *nama-perangkat*** di Drive, tanpa katalog dan tanpa kit.

Kerjakan di **komputer yang bersih**: laptop lain, atau komputer yang sama setelah Windows-nya diinstal ulang. Login ke Google dan siapkan kunci backup seperti di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) (bagian 11.1):

```powershell
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive keys set backup
```

### 7.1 Cari kapan semuanya berubah: `--timeline`

```powershell
.\jalantol.exe drive restore-drive --device studio --timeline
```

![Output restore-drive --timeline: dua baris run, yang pertama 7 file baru dengan --before 2026-12-25T04:07:00+07:00, yang kedua 1 file baru dan 7 berubah dengan --before 2026-12-25T04:07:23+07:00 dan tanda <- 7 of 7 earlier files changed at once](images/2026-12-25-selamat-dari-ransomware/07-timeline.png)

*Setiap baris adalah satu kali backup ("run"): kapan dimulai, berapa file, berapa yang baru, berapa yang **berubah**, dan berapa yang **berganti nama** (file lama yang muncul lagi dengan nama lebih panjang, seperti `laporan.docx.locked`). Baris yang mengubah banyak file sekaligus diberi tanda **`<- 7 of 7 earlier files changed at once`**. Kolom terakhir sudah berisi nilai `--before` yang siap disalin: "pulihkan seperti sebelum run ini".*

`--timeline` tidak mengunduh isi file, hanya membaca daftar file di Drive. Aman dicoba berkali-kali. Riwayat yang panjang biasanya terlihat seperti deretan baris kecil (beberapa file berubah setiap malam), lalu tiba-tiba satu baris besar. Baris besar itulah serangannya.

### 7.2 Cocokkan dengan folder yang teracak: `--compare`

Sebelum memulihkan, pastikan kamu memilih titik yang benar. `--compare` membandingkan isi backup pada titik itu dengan sebuah folder, tanpa menulis apa pun ke folder itu. Di contoh ini, disk komputer yang terinfeksi dicolokkan ke komputer bersih sebagai **disk kedua** (tanpa menjalankan program apa pun dari disk itu), sehingga foldernya terbaca sebagai `D:\Dokumen Penting`:

```powershell
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T04:07:23+07:00 --compare 'D:\Dokumen Penting'
```

![Output restore-drive --before --compare D:\Dokumen Penting: tujuh baris DIFFERENT dengan ukuran di folder dan di backup, satu baris NOT IN BACKUP BACA-INI-UNTUK-MEMULIHKAN-FILE.txt, ringkasan 7 files compared: 0 same, 7 different, 0 missing; 1 file here is not in the backup](images/2026-12-25-selamat-dari-ransomware/08-compare-folder-rusak.png)

*Semua tujuh file **DIFFERENT**: isinya di folder tidak sama dengan backup sebelum serangan. Folder besar dan terenkripsi? Tambahkan `--quick` untuk membandingkan nama dan ukuran saja, tanpa mengunduh apa pun; perubahan yang tidak mengubah ukuran tidak akan terlihat dengan cara ini. Catatan tebusan **NOT IN BACKUP**, karena ia baru muncul setelahnya. Untuk file yang ukurannya sama, Jalantol membandingkan hash isinya; untuk backup terenkripsi, salinannya diunduh dan didekripsi dulu di memori, tanpa ditulis ke disk.*

### 7.3 Pulihkan, lalu buktikan

Ganti `--compare` dengan folder tujuan yang **baru**:

```powershell
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T04:07:23+07:00 D:\Pulihan
.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T04:07:23+07:00 --compare D:\Pulihan
```

![Output restore-drive --before D:\Pulihan: Restored and verified 7 of 7 files into D:\Pulihan; lalu --compare D:\Pulihan: 7 files compared: 7 same, 0 different, 0 missing; 0 files here are not in the backup](images/2026-12-25-selamat-dari-ransomware/09-restore-sebelum.png)

*`Restored and verified 7 of 7 files`: setiap file diunduh, didekripsi, dan dicocokkan dengan checksum yang dicatat saat upload. Lalu `--compare` yang sama menyatakan **7 same**: folder pulihan identik dengan backup sebelum serangan. Baris `8 versions uploaded from 2026-12-25 04:07 on left out` menjelaskan bahwa versi yang di-upload sejak serangan (tujuh file teracak dan satu catatan) sengaja ditinggalkan.*

Folder `D:\Pulihan` harus belum ada; Jalantol tidak pernah menimpa folder yang sudah ada. Koneksi putus di tengah jalan? Jalankan perintah restore yang sama dengan `--resume`. File yang sudah terverifikasi dilewati.

Mau melihat daftar file di suatu titik tanpa mengunduh? Ganti folder tujuan dengan `--list`. Tanpa `--before`, `--list` menunjukkan versi **terbaru** setiap file, yang setelah serangan berarti versi teracak.

`--before` juga menerima tanggal saja, misalnya `--before 2026-12-25` (tengah malam waktu lokal), atau jam apa pun dalam format RFC 3339 seperti `2026-12-25T01:00:00+07:00` (`+07:00` adalah WIB). Kalau ragu, mundur sedikit lebih jauh. Lebih baik kehilangan beberapa jam pekerjaan daripada memulihkan file teracak.

> 🆕 **Diperbaiki di 0.8.5.** Saat membuat artikel ini, kami menemukan bug: kalau dua upload dimulai bersamaan, agent sebelum 0.8.5 kadang membuat folder yang sama dua kali di Drive, dan `restore-drive` hanya membaca salah satunya. Di simulasi tadi, daftar `--list` awalnya hanya menampilkan sebagian file. Sejak 0.8.5, folder tidak lagi dibuat ganda (juga saat dua komputer membuatnya bersamaan), upload baru selalu masuk ke salinan folder yang paling lama, dan `restore-drive` serta `fetch-kit` membaca **semua** salinan folder, termasuk yang dibuat versi lama. Kalau kamu pernah backup dengan versi lama, pakai `restore-drive` dari 0.8.5 atau lebih baru.

### 7.4 Punya recovery kit? Lebih baik lagi

Kalau kamu mengikuti [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) dan menyalakan **Keep a recovery kit on Drive**, kamu bisa memulihkan **snapshot tertentu** dengan nama dan struktur aslinya, termasuk file yang sempat dipindah — **tanpa perlu mengetik perintah terminal sekalipun**.

**Cara termudah (lewat Aplikasi Desktop di PC bersih):**

1. Instal Jalantol di komputer yang bersih, hubungkan akun Google yang sama di langkah 1, lalu buka bagian **Restore from a recovery kit (new computer)**.
2. Klik **Find on Drive** (atau **Browse** kalau kit `.jtkit` disimpan di hard disk offline).
3. Masukkan **Recovery key** (kosongkan jika sudah tersimpan di komputer ini), lalu klik **Show snapshots**.
4. Di dropdown **Snapshot**, pilih **#1** (snapshot terakhir sebelum serangan — lihat tanggal dan jumlah filenya, 7 file alih-alih 8 file).
5. Masukkan **Backup key** (untuk backup terenkripsi), pilih folder tujuan **baru** di **Restore into**, lalu klik **Restore snapshot**.

![Aplikasi Desktop Jalantol tab Drive backup dengan panel Restore from a recovery kit (new computer) terbuka: kit dari Drive dimuat, Snapshot #1 (7 files) dipilih, tujuan D:\Pulihan, status Restored and verified 7 files](images/2026-12-25-selamat-dari-ransomware/12-restore-kit-desktop.png)

*Semua proses dekripsi dan verifikasi checksum berjalan otomatis dengan indikator progres. Kalau perlu berhenti di tengah jalan, ada tombol **Stop restore**.*

**Cara lewat terminal (PowerShell / SSH):**

```powershell
.\jalantol.exe drive fetch-kit --device studio .\jalantol-studio.jtkit
.\jalantol.exe drive unpack .\jalantol-studio.jtkit --summary
.\jalantol.exe drive restore-kit .\jalantol-studio.jtkit D:\Pulihan --snapshot 1
```

`unpack --summary` menampilkan daftar snapshot beserta tanggalnya, jadi kamu bisa memilih nomor snapshot terakhir sebelum serangan.

> ⚠️ **Kit terbaru dibuat setelah serangan?** Tidak masalah. Kit berisi katalog lengkap, termasuk snapshot-snapshot lama yang bersih. Yang penting kamu memilih `--snapshot` yang benar, bukan yang terbaru.

---

## 8. Buktikan file yang kembali adalah file yang lama

"Restored and verified" berarti file cocok dengan yang dulu di-upload, dan `--compare` di [bagian 7.3](#73-pulihkan-lalu-buktikan) membuktikan folder pulihan sama persis dengan backup. Tapi apakah yang di-upload waktu itu benar-benar file yang sehat?

- **Punya salinan lain dari sebelum serangan**, misalnya di hard disk eksternal? Bandingkan backup dengan salinan itu: `.\jalantol.exe drive restore-drive --device studio --before 2026-12-25T04:07:23+07:00 --compare E:\Arsip-Sebelum`. Semua `same` berarti backup-mu identik dengan salinan yang kamu tahu sehat.
- **Tidak punya salinan lain?** Cara paling sederhana: **buka beberapa file penting**. Foto tampil, PDF terbaca, dokumen Word terbuka tanpa error. Kalau satu file saja masih rusak, kemungkinan besar titiknya terlalu baru. Lihat `--timeline` lagi, lalu ulangi dengan `--before` yang lebih awal ke folder baru.

---

## 9. Setelah pulih: bersihkan dulu, baru kembalikan

File sudah kembali, tapi **jangan buru-buru menyalinnya ke komputer lama**.

1. **Bersihkan komputer yang terinfeksi.** Cara yang paling aman adalah **instal ulang Windows**. Pemindaian antivirus bisa membantu, tetapi ransomware sering meninggalkan "pintu belakang" yang tidak terlihat.
2. **Ganti kata sandi penting dari komputer yang bersih**, terutama akun Google, email, dan perbankan. Ransomware modern sering mencuri kata sandi sebelum mengacak file.
3. **Cabut akses lama Jalantol ke Google**, lalu login ulang. Di [myaccount.google.com/permissions](https://myaccount.google.com/permissions), hapus akses aplikasi OAuth milikmu, lalu di komputer yang sudah bersih jalankan `.\jalantol.exe drive login ...` lagi. Token lama di komputer yang terinfeksi menjadi tidak berguna.
4. **Instal Jalantol dari sumber resmi**, bukan dari salinan di komputer yang terinfeksi. Lihat [panduan install Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md).
5. **Baru salin file pulihan** ke tempat semula, lalu jalankan backup baru. Isi folder sekarang sama dengan backup bersih, jadi penjaga tidak akan menahannya, dan snapshot baru ini menjadi titik bersih berikutnya. Kartu **Upload held** hilang dengan sendirinya setelah folder itu ter-backup normal lagi.
6. **Biarkan snapshot teracak tetap ada untuk sementara**, kalau sempat masuk. Setelah beberapa minggu dan kamu yakin semua aman, kamu boleh merapikan riwayat lewat **Storage → Review history**. Tidak ada keharusan; ukurannya biasanya kecil dibandingkan rasa aman.

---

## 10. Pencegahan: supaya serangan berikutnya tidak berbahaya

Kita tidak bisa menjamin ransomware tidak akan pernah masuk. Yang bisa kita jamin: **kalau masuk, kerugiannya kecil**. Gambaran arsitektur pertahanan berlapis 3-2-1 dengan Jalantol:

```mermaid
flowchart LR
    subgraph L1["Lapisan 1 · Perangkat Kerja (Windows / Mac / Linux)"]
        PC["Akun Standar +<br/>Controlled Folder Access"]
        SYNC["Sync antar-PC:<br/>--max-change 30% +<br/>.jalantol-trash (30 hari)"]
    end

    subgraph L2["Lapisan 2 · Google Drive (Off-site)"]
        GUARD["Ransomware Guard<br/>(Normal / Strict)"]
        SNAP["Backup Berversi Terenkripsi<br/>+ Recovery Kit (.jtkit)<br/>+ Drive Trash (30 hari)"]
        GUARD --> SNAP
    end

    subgraph L3["Lapisan 3 · Offline (Air-gapped)"]
        HDD["Hard Disk Eksternal<br/>(dicabut setelah dipakai)<br/>+ salinan .jtkit"]
        PM["Password Manager / Kertas<br/>Kunci Backup & Recovery"]
    end

    PC --> GUARD
    PC -. "Salin bulanan<br/>lalu cabut" .-> HDD
    SYNC -. "Berhenti (exit 5)<br/>jika > 30% berubah" .-> PC
```

Ini daftar pengaturan yang saya sarankan, dari yang paling penting.

### 10.1 Backup sesering pekerjaanmu berubah

Yang hilang dalam serangan adalah pekerjaan **sejak snapshot bersih terakhir**. Backup setiap malam berarti paling banyak kehilangan satu hari. Folder kerja yang aktif bisa dibackup lebih sering, atau dengan **Watch for changes**. Atur di tab **Schedules** (lihat bagian 6 di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md)). Penjaga ransomware bekerja untuk setiap jadwal, jadi backup yang sering tidak menambah risiko snapshot teracak.

### 10.2 Biarkan riwayat panjang

Ransomware tidak selalu langsung ketahuan. Ada yang mengacak pelan-pelan selama berminggu-minggu. Riwayat yang panjang memberimu titik bersih yang cukup jauh ke belakang. Saat merapikan lewat **Review history**, Jalantol memakai aturan bawaan **30 snapshot harian, 12 mingguan, 12 bulanan**, plus 3 versi terakhir per file. Kalau ragu, jangan merapikan sama sekali: Drive biasanya cukup lega.

### 10.3 Anggap serius kartu Upload held, dan atur penjaganya per folder

Kartu **Upload held**, angka di **Alerts**, dan notifikasinya adalah tanda paling awal yang akan kamu dapat. Jangan biasakan menekan **Upload anyway** tanpa membuka beberapa file yang disebutkan.

Setiap folder upload punya pengaturan penjaga sendiri, di bagian bawah pratinjau **New upload**:

![Bagian bawah dialog New upload: daftar file yang akan di-upload dan pilihan Ransomware guard: Normal: hold when much changes at once](images/2026-12-25-selamat-dari-ransomware/04b-pengaturan-penjaga.png)

- **Normal**: aturan di [bagian 3](#3-jalantol-menahan-backup-malam-itu). Cocok untuk kebanyakan folder.
- **Strict**: menahan perubahan yang lebih kecil: seperempat folder, satu file yang berubah jenis, satu catatan tebusan. Cocok untuk arsip yang hampir tidak pernah berubah, seperti scan dokumen atau foto lama.
- **Off**: tidak pernah menahan. Hanya untuk folder yang memang selalu ditulis ulang seluruhnya oleh aplikasi, seperti folder hasil render atau build. Lebih baik lagi, pisahkan folder seperti itu dari dokumen penting. 🔐 Setelah 0.8.7, memilih **Off** meminta konfirmasi Windows Hello, Touch ID, atau password.

### 10.4 Buktikan secara rutin bahwa restore berjalan

![Tab Recovery: Backup health 15 verified / 0 flagged versions; Last proven restore: just now; Recovery kit: just now, up to date, copy on Drive just now; Monthly test restore on; Recovery kit kept on Drive after new snapshots](images/2026-12-25-selamat-dari-ransomware/11-recovery-siap.png)

*Di tab **Recovery**, tiga baris ini yang ingin kamu lihat hijau: **Last proven restore** baru-baru ini, **Recovery kit** up to date dengan salinan di Drive, dan **Monthly test restore on**.*

- **Test restore** dan **Turn on monthly test restore**: Jalantol memulihkan contoh file sungguhan setiap bulan dan mencatat hasilnya. Restore yang belum pernah dicoba adalah restore yang belum tentu bisa.
- **Keep a recovery kit on Drive**: kit terbaru selalu menyusul ke Drive setelah snapshot baru. Dua kit terbaru disimpan; kit yang lebih lama dipindah ke Trash. Setiap kit memuat semua snapshot, jadi tidak ada snapshot yang hilang karenanya.

### 10.5 Simpan satu salinan offline (aturan 3-2-1)

Aturan lama yang tetap berlaku: **3 salinan, di 2 media berbeda, 1 di luar rumah**. Google Drive sudah menjadi salinan "di luar rumah". Tambahkan satu **hard disk eksternal yang dicabut setelah dipakai**, misalnya sebulan sekali: salin folder penting dan recovery kit (`.jtkit`) ke sana, lalu **cabut**. Ransomware tidak bisa mengacak disk yang tidak tercolok. Salinan ini juga yang bisa kamu pakai untuk `--compare` di [bagian 8](#8-buktikan-file-yang-kembali-adalah-file-yang-lama).

Simpan juga kunci backup dan kunci recovery di luar komputer: di **password manager**, atau dicetak di kertas dan disimpan di tempat aman, seperti di [artikel backup](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md) bagian 3. Kalau komputer harus diinstal ulang, vault Windows ikut hilang, tetapi salinan di password manager tidak.

### 10.6 Jangan beri tulis kalau tidak perlu

- **Share Jalantol read-only secara default.** Jalankan `jalantol serve` (atau `jalantol service install`) tanpa `--write` kecuali memang butuh upload dari perangkat lain.
- **Pakai `sync` satu arah** untuk sebagian besar keperluan (misalnya hasil training dari DGX Spark ke Windows). `--two-way` dan `--push` memberi kesempatan file teracak menyebar dua arah.
- **Pasang rem di sinkronisasi dengan `--max-change`.** Contoh:

  ```powershell
  .\jalantol.exe sync 100.64.0.10:7433 "D:\Dokumen Penting" --replace --max-change 30 --schedule 24h
  ```

  Kalau sinkronisasi itu akan **menimpa atau menghapus lebih dari 30%** file di sisi tujuan, ia berhenti **sebelum menulis apa pun**, menjelaskan alasannya, dan keluar dengan kode **5**:

  ![Output PowerShell jalantol.exe sync 100.64.0.10:7433 "D:\Dokumen Penting" --replace --max-change 30: Error stopped before writing anything: this run would overwrite or delete 7 of the 7 files in this folder (100%), more than --max-change 30%, dengan $LASTEXITCODE bernilai 5](images/2026-12-25-selamat-dari-ransomware/13-sync-max-change-berhenti.png)

  *Perhatikan tidak ada satu pun baris transfer yang dicetak sebelum pesan error: seluruh 7 file sehat di `D:\Dokumen Penting` sama sekali tidak disentuh.*

  `--schedule 24h` menjalankannya sekali sehari dan ikut menyimpan `--max-change`, jadi rem ini juga berlaku untuk jadwal yang berjalan tanpa ditunggui. `jalantol schedules` menampilkan hasil terakhirnya (`exit code 5 (stopped by --max-change)`) dan letak file log yang berisi alasannya. Pilih angka yang sedikit di atas perubahan normalmu: kalau biasanya hanya beberapa file berubah per malam, 30% sudah longgar.

- **🆕 Di Aplikasi Desktop (tab *Sync a folder*), rem ini sudah aktif otomatis di 30%** melalui pilihan **Safety limit: stop if more than `30% (default)` of files would change** (bisa diubah ke `10%`, `30%`, `50%`, `80%`, atau `Off`), lengkap dengan tombol **View log** untuk jadwal latar belakang dan panel **Trash (`.jalantol-trash`)** untuk memulihkan file terhapus dalam satu klik:

  ![Aplikasi Desktop Jalantol tab Sync a folder: mode Two-way dengan Sync deletions aktif, Safety limit stop if more than 30% (default), jadwal latar belakang once a day dengan tombol View log, dan panel Trash (.jalantol-trash) menampilkan dua file terhapus dengan tombol Restore](images/2026-12-25-selamat-dari-ransomware/14-desktop-sync-safety-limit.png)

- **Jaring pengaman `.jalantol-trash` untuk sinkronisasi dua arah (`--two-way --delete`).** Kalau ransomware menghapus file di salah satu perangkat (di bawah batas `--max-change`) lalu sinkronisasi berjalan, versi di perangkat lain **tidak langsung lenyap** — Jalantol memindahkannya ke `.jalantol-trash/YYYY-MM-DD/` selama 30 hari. Kamu bisa mengembalikannya lewat tombol **Restore** di Aplikasi Desktop di atas, atau lewat terminal:

  ![Output PowerShell jalantol.exe trash list dan jalantol.exe trash restore mengembalikan Kerja/Laporan-Q3.docx dari folder .jalantol-trash](images/2026-12-25-selamat-dari-ransomware/15-trash-list-restore.png)

- **Bekerja dengan akun Windows standar**, bukan Administrator, untuk kegiatan sehari-hari. Banyak ransomware butuh hak admin untuk menghapus *shadow copy* Windows dan menyebar.

### 10.7 Lapisan dasar lainnya

- Nyalakan **Windows Security** (Microsoft Defender) dan **Controlled folder access** (Windows Security → Virus & threat protection → Manage ransomware protection). Fitur ini **memblokir** program yang tidak dikenal mengubah folder yang dilindungi (Documents, Pictures, Desktop, dan folder yang kamu tambahkan), lalu memunculkan notifikasi bahwa perubahan diblokir. Windows tidak bertanya lebih dulu. Kalau Jalantol perlu menulis ke folder itu, misalnya saat restore atau `sync`, izinkan sekali lewat **Allow an app through Controlled folder access** → **Add an allowed app** → **Recently blocked apps**, lalu pilih `jalantol.exe`.
- **Update Windows dan aplikasi** secara rutin. Banyak ransomware masuk lewat celah lama yang sebenarnya sudah ditambal.
- **Waspadai lampiran dan "crack"**. Pintu masuk ransomware yang paling sering adalah file yang kita buka sendiri: invoice palsu di email, installer bajakan, atau dokumen dengan makro.
- Nyalakan **verifikasi dua langkah** di akun Google.

### 10.8 Waspadai token Google kadaluarsa 7 hari (OAuth Testing Mode)

Satu jebakan yang sering membuat orang baru sadar backup-nya sudah berhenti berminggu-minggu **setelah** kena ransomware: kalau aplikasi OAuth Google Cloud kamu masih berada di status **Testing**, Google **otomatis mencabut refresh token setiap 7 hari** dengan error `invalid_grant`.

- Cek secara berkala di tab **Overview** / **Recovery** (atau lewat `jalantol drive status --device NAMA --check`) bahwa backup terakhir memang baru berjalan.
- Kalau muncul `invalid_grant`, klik **Reconnect** di dashboard (atau jalankan `jalantol drive login ...` lagi), lalu pertimbangkan memindahkan status aplikasi OAuth di Google Cloud Console → **Google Auth Platform → Audience** dari *Testing* ke *In production* (untuk akun pribadi dengan scope `drive.file`, tidak perlu verifikasi publik selama hanya kamu yang memakainya).

### 10.9 Checklist kesiapan 15 menit (kerjakan sebelum insiden)

- [ ] Backup terenkripsi berjalan terjadwal minimal sekali sehari, dan tidak berhenti karena token OAuth 7 hari.
- [ ] **Ransomware guard** aktif (`Normal` untuk folder kerja, `Strict` untuk arsip scan/foto lama).
- [ ] **Monthly test restore** menyala dan **Keep a recovery kit on Drive** aktif di tab **Recovery**.
- [ ] **Backup key** dan **Recovery key** tersimpan di password manager atau kertas (bukan hanya di laptop ini).
- [ ] Ada minimal satu **hard disk eksternal offline** (dicabut setelah dipakai) berisi salinan penting + file `.jtkit`.
- [ ] Sinkronisasi antar-perangkat memakai `--max-change 30` (atau **Safety limit 30%** di Aplikasi Desktop), dan share tetap read-only kecuali benar-benar perlu `--write`.

---

## 11. Jujur soal batasnya

Backup berversi adalah pertahanan yang kuat, dan penjaga ransomware menambah satu lapis lagi, tapi keduanya bukan sihir. Ini batasnya:

- **Ransomware yang menyamar sebagai kamu.** Program jahat yang berjalan dengan akun Windows-mu bisa memakai apa saja yang bisa kamu pakai, termasuk akses Jalantol ke Google Drive. Jalantol hanya meminta izin `drive.file`: ia hanya bisa melihat dan mengubah **file yang dibuatnya sendiri**, bukan seluruh Drive-mu. Tetapi file-file itu justru backup-mu. Secara teori, malware yang ditulis khusus untuk itu bisa memindahkannya ke Trash. Karena itu:
  - **Jalantol memberi tahu.** Kalau salinan backup dipindah ke Trash atau dihapus **di luar Jalantol**, ia mencatatnya di **Activity log** (misalnya "3 backup copies were moved to the Drive Trash outside Jalantol"), menghitungnya di tab **Recovery**, dan mengingatkan bahwa Trash hanya menyimpannya 30 hari. Peringatannya hilang sendiri setelah file dikembalikan dari Trash.
  - **Trash Google Drive menyimpan file selama 30 hari.** Pulihkan dari Trash sebelum batas itu.
  - **Salinan offline** ([bagian 10.5](#105-simpan-satu-salinan-offline-aturan-3-2-1)) tidak bisa disentuh sama sekali.
  - Setelah serangan, **cabut akses** Jalantol ke Google ([bagian 9](#9-setelah-pulih-bersihkan-dulu-baru-kembalikan)).
- **🔐 Konfirmasi Upload anyway mempersulit, bukan menjamin.** Ia mencegah program jahat memakai dashboard atau perintah Jalantol untuk meloloskan upload-nya sendiri. Malware yang ditulis khusus untuk Jalantol dan berjalan dengan akunmu masih bisa mencoba mengubah data lokal Jalantol secara langsung. Di server tanpa layar, konfirmasi ini tidak ada.
- **Penjaga bisa dilewati.** Ransomware yang mengacak kurang dari separuh folder per hari, dan hanya file yang jenisnya selalu terlihat acak (ZIP, video, file yang sudah terenkripsi), bisa lolos dari semua aturan. Folder dengan kurang dari 5 file tidak diperiksa aturan "separuh folder". Pemeriksaan "terlihat terenkripsi" hanya membaca 4 KiB pertama, jadi ransomware yang hanya mengacak bagian tengah file tidak terlihat olehnya. Itu sebabnya riwayat panjang ([bagian 10.2](#102-biarkan-riwayat-panjang)) dan `--timeline` tetap penting.
- **Penjaga tidak menghentikan ransomware.** Ia hanya mencegah file teracak masuk ke backup. File di laptopmu tetap teracak; yang menyelamatkannya adalah snapshot lama.
- **Pekerjaan sejak backup bersih terakhir hilang.** Jadwal yang lebih sering memperkecil jendela ini, tetapi tidak menghilangkannya.
- **Enkripsi Jalantol melindungi kerahasiaan, bukan keberadaan.** Backup terenkripsi tidak bisa dibaca Google atau siapa pun tanpa kuncimu. Itu melindungimu dari ransomware yang **mengancam menyebarkan data**, selama kuncinya tidak ikut dicuri dari komputer. Enkripsi tidak mencegah file dihapus.

---

## 12. Troubleshooting dan FAQ

**Upload saya ditahan, padahal saya yang mengubah semua file.**
Itu wajar setelah, misalnya, mengonversi semua foto atau mengganti nama banyak file sekaligus. Buka beberapa file yang disebutkan; kalau semuanya baik, klik **Upload anyway** di kartu **Upload held** (atau di pratinjau **New upload**). Satu upload berikutnya lolos, lalu penjaganya aktif lagi.

**🔐 Upload anyway gagal dengan `Local OS authorization failed`.**
Konfirmasinya ditolak, kedaluwarsa, atau tidak tersedia, jadi upload tetap ditahan. Di Windows, pastikan Windows Hello (minimal PIN) sudah diatur di **Settings → Accounts → Sign-in options**. Di Linux dengan desktop, pasang polkit policy Jalantol sekali (lihat [artikel DGX Spark](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md)). Konfirmasi muncul di layar komputer yang menjalankan dashboard, bukan di HP atau laptop yang membukanya dari jauh. Kalau kamu sedang login di layar komputer itu, `--allow` lewat SSH ditolak.

**Folder hasil render atau build selalu ditahan.**
Itu wajar: aplikasinya menulis ulang semua file setiap kali. Atur **Ransomware guard** folder itu ke **Off** di dialog **New upload** ([bagian 10.3](#103-anggap-serius-kartu-upload-held-dan-atur-penjaganya-per-folder)), atau pisahkan folder itu dari dokumen penting.

**`drive status --check` keluar dengan kode 6.**
Ada yang perlu dilihat; baris `To do:` di outputnya menyebutkan apa. Kode 6 bukan error: perintahnya berhasil membaca katalog dan menemukan sesuatu, misalnya upload yang ditahan.

**Kartu Upload held tidak mau hilang.**
Kartu itu hilang setelah folder tersebut berhasil ter-backup tanpa peringatan, atau setelah **Upload anyway**. Selama isi foldernya masih teracak, setiap jadwal akan ditahan lagi, dan itu memang yang kita mau.

**`--list` masih menampilkan file teracak meskipun sudah memakai `--before`.**
Waktunya kurang awal, atau zona waktunya salah. Pakai nilai dari kolom terakhir `--timeline`; nilai itu sudah lengkap dengan zona waktu. Waktu tanpa zona, seperti `--before 2026-12-25T02:25:13`, ditolak dengan pesan `give a date like 2026-12-20, or a time like 2026-12-20T08:00:00+07:00`.

**`--timeline` atau `--list` hanya menampilkan sebagian file.**
Pastikan memakai Jalantol 0.8.5 atau lebih baru (`.\jalantol.exe --version`). Versi sebelumnya bisa melewatkan file di folder yang terbuat ganda di Drive (lihat catatan di [bagian 7.3](#73-pulihkan-lalu-buktikan)).

**`choose a new output folder, or add --resume to continue an earlier restore into it`.**
`restore-drive` dan restore dari dashboard selalu menulis ke folder **baru**. Pilih nama folder yang belum ada, misalnya `D:\Pulihan-2`. `--resume` hanya untuk melanjutkan restore yang sama yang tadi terputus.

**Sebagian file `Failed:`.**
Biasanya kuncinya salah: file dari perangkat dengan kunci backup berbeda. File lain tetap dipulihkan. Periksa kunci dengan `.\jalantol.exe drive keys status`.

**Ransomware mengganti nama file (`.locked`, `.encrypted`).**
Tidak masalah. Nama asli ada di snapshot lama. `--before` mengabaikan file bernama baru karena di-upload setelah serangan. Di dashboard, file bernama baru muncul sebagai `Added` dan yang asli sebagai `Removed` saat Compare. Penjaga juga menghitung penggantian nama massal sebagai perubahan.

**`sync` berhenti dengan `stopped before writing anything: this run would overwrite ...`.**
Itu rem `--max-change` bekerja, dan kode keluarnya 5. Periksa folder sumbernya dulu. Kalau perubahannya memang benar, jalankan sekali dengan angka yang lebih tinggi (misalnya `--max-change 100`) atau tanpa `--max-change`.

**Backup malam tiba-tiba gagal dengan error `invalid_grant` setelah 7 hari.**
Aplikasi OAuth di Google Cloud Console masih berada di mode **Testing**, yang memang membatasi masa berlaku token hanya 7 hari. Jalankan `jalantol drive login ...` lagi (atau klik **Reconnect** di dashboard), lalu ubah status aplikasi OAuth di Google Cloud Console ke *In production* supaya token tidak mati setiap minggu (lihat [bagian 10.8](#108-waspadai-token-google-kadaluarsa-7-hari-oauth-testing-mode)).

**Ransomware menghapus sebagian file dan sinkronisasi `--two-way --delete` sempat jalan.**
Jangan panik — file yang terhapus di sisi tujuan dipindahkan dulu ke folder `.jalantol-trash/YYYY-MM-DD/` selama 30 hari. Buka panel **Trash (`.jalantol-trash`)** di tab **Sync a folder** Aplikasi Desktop lalu klik **Check trash → Restore**, atau jalankan `jalantol trash list "<folder>"` dan `jalantol trash restore "<folder>" <path>` di terminal.

**Saya sudah terlanjur merapikan riwayat lewat Review history.**
Cek **Trash** Google Drive. Objek yang dihapus Jalantol masuk ke sana dan bertahan 30 hari. Kembalikan objeknya (Restore di Trash), lalu jalankan `restore-drive` lagi.

**Apakah membayar tebusan pilihan yang masuk akal?**
Kalau backup-mu sehat, tidak perlu. Membayar tidak menjamin kunci dikirim, dan pelaku tahu kamu mau membayar. Kalau menyangkut data orang lain (data pelanggan, data karyawan), konsultasikan dengan tim IT atau ahli hukum.

---

## 13. Contekan

```powershell
# 0. Kartu "Upload held" + file tidak bisa dibuka: putuskan jaringan, JANGAN klik Upload anyway,
#    Pause all di dashboard, jangan hapus apa pun di Drive.
#    Hentikan sinkronisasi terjadwal dari perangkat itu:
.\jalantol.exe schedules
.\jalantol.exe sync <alamat> "<folder>" --unschedule

# 1. Dashboard: Backups -> Compare (cari snapshot terakhir yang bersih) -> Restore folder

# 2. Terminal, dari komputer yang bersih:
.\jalantol.exe drive login "$HOME\Documents\client_secret_xxxx.json"
.\jalantol.exe drive keys set backup
.\jalantol.exe drive restore-drive --device studio --timeline
.\jalantol.exe drive restore-drive --device studio --before <nilai dari timeline> --list
.\jalantol.exe drive restore-drive --device studio --before <nilai dari timeline> --compare 'D:\Dokumen Penting'
.\jalantol.exe drive restore-drive --device studio --before <nilai dari timeline> D:\Pulihan
.\jalantol.exe drive restore-drive --device studio --before <nilai dari timeline> --resume D:\Pulihan
.\jalantol.exe drive restore-drive --device studio --before <nilai dari timeline> --compare D:\Pulihan

# 3. Dengan recovery kit: pilih snapshot sebelum serangan
.\jalantol.exe drive fetch-kit --device studio .\jalantol-studio.jtkit
.\jalantol.exe drive unpack .\jalantol-studio.jtkit --summary
.\jalantol.exe drive restore-kit .\jalantol-studio.jtkit D:\Pulihan --snapshot 1

# 4. Komputer tanpa layar (SSH): cek, dan loloskan upload kalau perubahannya milikmu
.\jalantol.exe drive status --device studio --check
.\jalantol.exe drive holds --device studio
.\jalantol.exe drive holds --device studio --allow Archive   # 🔐 setelah 0.8.7: minta konfirmasi kalau kamu login di layar

# 5. Pencegahan: Recovery -> Test restore, Turn on monthly test restore, Keep a recovery kit on Drive
#    + hard disk eksternal yang dicabut + kunci di password manager
#    + rem di sinkronisasi:
.\jalantol.exe sync <alamat> "<folder>" --replace --max-change 30 --schedule 24h

# 6. Pulihkan file terhapus dari .jalantol-trash (saat memakai --two-way --delete):
.\jalantol.exe trash list "<folder>"
.\jalantol.exe trash restore "<folder>" <path-file>
.\jalantol.exe trash restore "<folder>" --day 2026-12-25   # 🆕 pulihkan semua file hari itu (tidak menimpa file yang ada)
```

---

Ransomware menakutkan karena membuat kita merasa tidak punya pilihan. Backup berversi yang sudah pernah diuji mengembalikan pilihan itu: alih-alih membayar, kamu cukup memilih snapshot kemarin. Dan dengan penjaga yang menahan backup mencurigakan, sering kali snapshot kemarin itu tetap menjadi yang terbaru. Luangkan 15 menit hari ini untuk memeriksa tab **Recovery**, menyalakan test restore bulanan, dan menyiapkan satu hard disk offline. Semoga kamu tidak pernah butuh artikel ini. Kalau ada langkah yang membingungkan, kabari kami supaya panduan ini bisa diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Diperbarui untuk Jalantol 0.8.6 (dengan pratinjau fitur Desktop Sync terbaru yang ditandai 🆕). "Ransomware" di artikel ini adalah simulasi yang tidak berbahaya: skrip yang mengganti isi file di folder uji dengan data acak dan menulis catatan tebusan palsu. Tidak ada program jahat sungguhan yang dijalankan. Screenshot dashboard (`02`–`06`, `10`, `11`) diambil dari dashboard asli Jalantol (agent, katalog terenkripsi, dan halaman web yang sama) yang dijalankan di lingkungan uji repository dengan **server Google Drive simulasi**, sehingga nama perangkat `studio`, isi folder, angka kapasitas, dan waktunya adalah data demo. Semua langkah benar-benar dijalankan: backup bersih, jadwal harian, serangan simulasi, jadwal yang ditahan (dijalankan lewat **Run now** di tab Schedules alih-alih menunggu jam 01:00), peringatan di pratinjau, Upload anyway, Compare, dialog Restore folder, test restore, dan recovery kit di Drive. Screenshot PowerShell (`01`, `07`–`09`, `13`, `15`) berisi output asli build Windows Jalantol: `drive restore-drive` (`--timeline`, `--compare`, dan restore sungguhan) terhadap server Drive simulasi, serta `sync --replace --max-change 30` (kode keluar `5`) dan `trash list`/`trash restore` terhadap share demo lokal di `127.0.0.1` yang ditulis ulang menjadi `100.64.0.10:7433`. Screenshot Aplikasi Desktop (`12`, `14`) diambil dari halaman web asli `setup.html` dan `sync.html` dengan bridge demo. Di screenshot, folder ditampilkan sebagai `D:\Dokumen Penting` dan `D:\Pulihan`. Di komputer sungguhan, menyimpan kunci dan beberapa tindakan lain meminta konfirmasi Windows Hello, yang tidak muncul di lingkungan uji. Kunci dan alamat di lingkungan uji hanya contoh. Notifikasi desktop dan perintah `drive status`/`drive holds` diuji di test repository, tetapi tidak difoto. Bagian 🔐 juga hanya diuji di test repository dengan jawaban simulasi; jendela konfirmasi aslinya tidak difoto. Skrip pembuat semua screenshot ada di `scripts/docs/ransomware-shots.cjs`.*
