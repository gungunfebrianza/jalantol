---
title: "Panduan Lengkap Install Jalantol di Mac (Apple Silicon) untuk Pemula"
date: 2026-12-25 07:51
author: Tim pengembang Jalantol
version: Jalantol 0.8.2; bagian 🆕 untuk 0.8.4 dan rilis sesudahnya
tags: [tutorial, macos, mac, apple-silicon, pemula, instalasi, tailscale, google-drive]
---

# Panduan Lengkap Install Jalantol di Mac (Apple Silicon) untuk Pemula

Halo teman-teman komunitas! 👋

Setelah [panduan Windows](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md) dan [panduan DGX Spark](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md), pertanyaan berikutnya yang paling sering masuk: *"Kak, kalau di Mac gimana? Kok nggak ada file `.dmg`-nya?"*

Betul, tidak ada `.dmg` dan tidak ada aplikasi yang tinggal diseret ke folder Applications. Untuk Mac, Jalantol dirilis sebagai satu arsip `.tar.gz` berisi dua program. Kamu cukup mengekstraknya, memberi tahu macOS bahwa file itu memang kamu percaya, lalu menjalankannya.

Di artikel ini saya ajak kamu dari nol: memeriksa Mac, mengunduh, memastikan unduhannya asli, melewati Gatekeeper dengan aman, menaruh Jalantol di folder yang rapi, sampai membagikan folder ke HP dan membuka aplikasi desktopnya. Semua perintah di screenshot terminal dijalankan sungguhan di Mac Apple silicon dengan arsip rilis 0.8.2.

Siapkan kopi, kita mulai. ☕

---

## Daftar isi

1. [Sebenarnya Jalantol itu apa?](#1-sebenarnya-jalantol-itu-apa)
2. [Yang perlu disiapkan](#2-yang-perlu-disiapkan)
3. [Mengenal Terminal (tenang, tidak seseram kelihatannya)](#3-mengenal-terminal-tenang-tidak-seseram-kelihatannya)
4. [Langkah 1: Pastikan Mac kamu Apple silicon](#4-langkah-1-pastikan-mac-kamu-apple-silicon)
5. [Langkah 2: Unduh Jalantol dari GitHub](#5-langkah-2-unduh-jalantol-dari-github)
6. [Langkah 3: Pastikan file unduhan asli (cek SHA-256)](#6-langkah-3-pastikan-file-unduhan-asli-cek-sha-256)
7. [Langkah 4: Ekstrak dan lepaskan tanda karantina Gatekeeper](#7-langkah-4-ekstrak-dan-lepaskan-tanda-karantina-gatekeeper)
8. [Langkah 5: Pindahkan ke folder permanen dan tambahkan ke PATH](#8-langkah-5-pindahkan-ke-folder-permanen-dan-tambahkan-ke-path)
9. [Langkah 6: Tes pertama, cek versi](#9-langkah-6-tes-pertama-cek-versi)
10. [Bagian A: Berbagi folder lewat browser](#10-bagian-a-berbagi-folder-lewat-browser)
11. [Bagian B: Akses dari HP atau laptop lain dengan Tailscale](#11-bagian-b-akses-dari-hp-atau-laptop-lain-dengan-tailscale)
12. [Bagian C: Aplikasi desktop di Mac](#12-bagian-c-aplikasi-desktop-di-mac)
13. [Bagian D: Backup Google Drive lewat Terminal](#13-bagian-d-backup-google-drive-lewat-terminal)
14. [Sync otomatis dengan Keychain dan launchd (mulai 0.8.4)](#14-sync-otomatis-dengan-keychain-dan-launchd-mulai-084)
15. [Update ke versi baru](#15-update-ke-versi-baru)
16. [Cara uninstall yang bersih](#16-cara-uninstall-yang-bersih)
17. [Troubleshooting: masalah yang sering ditanyakan](#17-troubleshooting-masalah-yang-sering-ditanyakan)
18. [Penutup](#18-penutup)

---

## 1. Sebenarnya Jalantol itu apa?

Jalantol adalah **satu program kecil buatan Rust** untuk tiga hal:

| Fitur | Penjelasan sederhana | Perintah |
| --- | --- | --- |
| **Berbagi folder** | Folder di Mac kamu bisa dibuka dari browser di HP atau laptop lain: lihat isi, unduh, bahkan unggah file. | `jalantol serve` |
| **Transfer dan sinkronisasi** | Salin file atau sinkronkan folder antar-komputer lewat terminal, dengan verifikasi SHA-256 dan resume kalau koneksi putus. | `jalantol get`, `send`, `sync` |
| **Backup ke Google Drive** | Upload folder ke Google Drive kamu sendiri, dengan jadwal, verifikasi, restore, dan enkripsi opsional. | `jalantol drive` atau aplikasi desktop |

Koneksi antar-perangkat lewat **Tailscale**, jaringan privat terenkripsi yang gratis untuk pemakaian pribadi. Folder kamu **tidak** dibuka ke internet publik.

Di dalam arsip Mac ada **dua program**:

- **`jalantol`**: program utama, dijalankan dari Terminal. Semua fitur ada di sini.
- **`jalantol-desktop`**: aplikasi berjendela untuk backup Google Drive dan berbagi folder tanpa terminal. Aplikasi ini menjalankan `jalantol` di belakang layar, jadi **kedua file wajib berada di folder yang sama**.

---

## 2. Yang perlu disiapkan

- **Mac dengan chip Apple** (M1, M2, M3, M4, dan seterusnya). Rilis Mac sampai 0.8.4 hanya untuk Apple silicon (`macos-arm64`). Cara memeriksanya ada di Langkah 1. 🆕 Rilis 0.8.5 memakai satu arsip `macos-universal` untuk Apple silicon maupun Intel.
- **Sekitar 30 MB ruang disk.** Arsipnya 11 MB.
- **Koneksi internet** untuk mengunduh.
- **Untuk akses dari perangkat lain:** akun [Tailscale](https://tailscale.com/) (gratis), di Mac dan di perangkat yang akan mengakses.
- **Untuk backup Google Drive:** akun Google dan *OAuth client* buatanmu sendiri. Cara membuatnya sama persis dengan di Windows, lihat [panduan Windows bagian 12.2](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#122-membuat-oauth-client-di-google-cloud-sekali-saja).

Tidak perlu Homebrew, Xcode, atau hak administrator untuk instalasinya. Jalantol berjalan sebagai user biasa.

> 🖥️ **Mac Intel?** Sampai 0.8.4 belum ada build rilis untuk Mac Intel. Kamu masih bisa membangunnya dari source dengan Rust, lihat bagian *Build from source* di [README](../../README.md#get-jalantol). 🆕 Rilis 0.8.5 memakai satu arsip **`macos-universal`** yang berjalan di Mac Intel maupun Apple silicon. Langkahnya sama, ganti saja `macos-arm64` dengan `macos-universal` di nama file.

---

## 3. Mengenal Terminal (tenang, tidak seseram kelihatannya)

Sebagian besar langkah di artikel ini memakai **Terminal**, aplikasi bawaan macOS.

**Cara membuka Terminal:**

- Tekan **⌘ Command + Spasi** untuk membuka Spotlight, ketik `Terminal`, lalu tekan **Return**.
- Atau buka **Finder → Applications → Utilities → Terminal**.

**Enam hal yang perlu kamu tahu:**

1. Tulisan seperti `nama@MacBook-Air ~ %` disebut **prompt**. `nama` adalah nama user kamu, dan kata sebelum `%` adalah folder tempat kamu berada. Tanda `~` berarti folder rumahmu, `/Users/nama`.
2. Ketik perintah, lalu tekan **Return** untuk menjalankannya.
3. Untuk menjalankan program di folder yang sedang aktif, awali dengan `./`, contohnya `./jalantol`.
4. **Control+C** (bukan Command+C) menghentikan program yang sedang berjalan. Kamu akan memakainya untuk mematikan `jalantol serve`.
5. Path yang mengandung spasi harus diapit tanda kutip, misalnya `"~/Foto Liburan"`. Tanda `~` di dalam kutip tidak diubah, jadi lebih aman tulis `~/"Foto Liburan"`.
6. **Trik favorit saya:** seret folder dari Finder ke jendela Terminal. Path lengkapnya langsung tertulis, lengkap dengan spasi yang sudah di-*escape*.

Mac modern memakai shell **zsh**. Setiap blok kode bertanda `bash` di artikel ini adalah perintah yang kamu ketik atau salin-tempel ke Terminal. Sintaksnya berlaku sama di zsh.

---

## 4. Langkah 1: Pastikan Mac kamu Apple silicon

Cara klik: menu Apple (logo apel di kiri atas) → **About This Mac**. Kalau di baris **Chip** tertulis *Apple M…*, berarti Apple silicon. Kalau tertulis *Processor … Intel*, lihat catatan Mac Intel di bagian 2.

Cara Terminal:

```bash
uname -m
sw_vers
```

![Terminal Mac: uname -m menampilkan arm64, sw_vers menampilkan versi macOS](images/2026-12-25-install-jalantol-di-mac/01-cek-mac.png)

*`arm64` berarti Apple silicon, dan kamu butuh arsip **macos-arm64**. Kalau yang keluar `x86_64`, itu Mac Intel. 🆕 Mulai 0.8.5, arsip `macos-universal` cocok untuk keduanya.*

---

## 5. Langkah 2: Unduh Jalantol dari GitHub

**Selalu unduh dari halaman rilis resmi**, jangan dari mirror atau grup chat.

1. Buka **<https://github.com/gungunfebrianza/jalantol/releases/latest>** di Safari atau Chrome.
2. Gulir ke bagian **Assets**.
3. Unduh dua file:
   - `Jalantol-0.8.2-macos-arm64.tar.gz`, programnya.
   - `Jalantol-0.8.2-macos-arm64.tar.gz.sha256`, "sidik jari" untuk memeriksa keaslian arsip.

Keduanya masuk ke folder **Downloads** (`/Users/nama/Downloads`).

> ⚠️ **Safari kadang membuka arsip secara otomatis.** Kalau di Downloads kamu melihat folder `Jalantol-0.8.2-macos-arm64` dan bukan file `.tar.gz`, berarti pengaturan **Safari → Settings → General → Open "safe" files after downloading** sedang aktif. Matikan pengaturan itu, hapus hasil unduhan tadi, lalu unduh ulang. Pengecekan SHA-256 di langkah berikutnya butuh file `.tar.gz` yang asli.

**Lebih suka Terminal?** Ini cara yang sama dengan `curl`:

```bash
cd ~/Downloads
U=https://github.com/gungunfebrianza/jalantol/releases/download/v0.8.2/Jalantol-0.8.2-macos-arm64.tar.gz
curl -LO "$U"
curl -LO "$U.sha256"
```

> 📝 **Catatan versi:** artikel ini ditulis untuk **Jalantol 0.8.2**. Kalau saat kamu membaca sudah ada versi lebih baru, langkahnya tetap sama. Ganti saja angka `0.8.2` pada nama file. Rilis untuk Mac tersedia mulai 0.8.1.

---

## 6. Langkah 3: Pastikan file unduhan asli (cek SHA-256)

**SHA-256** adalah sidik jari digital sebuah file. Mengubah satu byte saja menghasilkan sidik jari yang sama sekali berbeda. File `.sha256` berisi sidik jari resminya, dan macOS sudah punya alat pencocoknya: `shasum`.

```bash
cd ~/Downloads
ls Jalantol-0.8.2-macos-arm64*
shasum -a 256 -c Jalantol-0.8.2-macos-arm64.tar.gz.sha256
```

![Terminal: dua file unduhan di Downloads, lalu shasum menjawab OK](images/2026-12-25-install-jalantol-di-mac/02-cek-sha256.png)

*`OK` berarti arsip kamu identik dengan yang kami terbitkan. Kalau yang muncul `FAILED`, jangan diekstrak.*

Untuk rilis 0.8.2, sidik jari arsip Mac adalah:

```text
56a0d48e858fe67959e50aa5e08957f6b874830766dc888504e0daa40afcc399
```

**Kalau hasilnya FAILED:** hapus arsipnya dan unduh ulang dari halaman rilis resmi. Biasanya ini karena unduhan terputus, atau Safari sudah membuka arsipnya (lihat catatan di Langkah 2). Kalau tetap gagal, kabari kami lewat Issues di GitHub.

---

## 7. Langkah 4: Ekstrak dan lepaskan tanda karantina Gatekeeper

### 7.1 Ekstrak

```bash
tar -xzf Jalantol-0.8.2-macos-arm64.tar.gz
ls Jalantol-0.8.2-macos-arm64
```

Cara klik juga boleh: klik dua kali file `.tar.gz` di Finder, dan Archive Utility akan mengekstraknya.

| Isi | Fungsi |
| --- | --- |
| `jalantol` | Program utama untuk Terminal (±14 MB). |
| `jalantol-desktop` | Aplikasi desktop untuk backup Google Drive dan berbagi folder (±9 MB). |
| `START-HERE.txt` | Petunjuk singkat dalam bahasa Inggris. |
| `Guide/` | Panduan lengkap Google Drive (`README.md`) beserta gambar-gambarnya. |

Arsip `.tar.gz` menyimpan izin eksekusi, jadi **tidak perlu `chmod +x`**.

> 🆕 **Rilis 0.8.5** berisi `Jalantol.app` (aplikasi desktop, dengan `jalantol` di dalamnya) dan file `jalantol` yang merupakan link ke program di dalam app itu. Semua perintah di artikel ini tetap sama, termasuk `xattr -dr` dan PATH, karena keduanya bekerja untuk seluruh folder.

### 7.2 Kenapa macOS menolak menjalankannya?

Ini bagian yang paling sering bikin pengguna Mac bingung, jadi saya jelaskan terus terang.

Setiap file yang diunduh lewat browser diberi **tanda karantina** (`com.apple.quarantine`) oleh macOS. Saat file bertanda itu dijalankan, **Gatekeeper** memeriksa apakah programnya ditandatangani developer terdaftar Apple dan sudah di-*notarize*. Build Mac Jalantol **belum** melalui itu. Tertulis juga di `START-HERE.txt`: *"This build is unsigned."* Programnya hanya bertanda tangan *ad-hoc* dari proses build, bukan sertifikat Apple Developer.

Akibatnya, kalau kamu langsung menjalankan `./jalantol`, macOS bisa menampilkan jendela **"jalantol" Not Opened** dengan pesan bahwa Apple tidak bisa memverifikasi program ini bebas malware. Ini **bukan** tanda virus. macOS hanya bilang, *"Saya tidak kenal penerbit program ini."*

Tanda karantina dari arsip juga ikut menempel ke file hasil ekstrak, baik lewat `tar` maupun Archive Utility. Kamu bisa melihatnya sendiri:

```bash
xattr Jalantol-0.8.2-macos-arm64/jalantol
```

### 7.3 Lepaskan tanda karantinanya

Karena SHA-256 sudah cocok di Langkah 3, kamu bisa memberi tahu macOS bahwa folder ini memang kamu percaya. Satu perintah ini menghapus tanda karantina dari **semua** file di folder (`-r` artinya rekursif), termasuk `jalantol-desktop`:

```bash
xattr -dr com.apple.quarantine Jalantol-0.8.2-macos-arm64
xattr Jalantol-0.8.2-macos-arm64/jalantol
```

![Terminal: tar mengekstrak arsip, xattr menampilkan com.apple.quarantine, lalu setelah xattr -dr hanya tersisa com.apple.provenance](images/2026-12-25-install-jalantol-di-mac/03-ekstrak-dan-karantina.png)

*Sebelum: ada `com.apple.quarantine`. Sesudah: tanda itu hilang. `com.apple.provenance` yang tersisa adalah catatan asal file dari macOS sendiri. Biarkan saja, tidak mengganggu.*

> 💡 **Diunduh dengan `curl`?** File yang diunduh lewat Terminal biasanya tidak diberi tanda karantina, jadi `xattr` pertama tidak menampilkan `com.apple.quarantine`. Menjalankan `xattr -dr` tetap aman, hanya tidak ada yang dihapus.

**Ada cara klik juga.** Kalau kamu sudah terlanjur melihat jendela "Not Opened", klik **Done**, lalu buka **System Settings → Privacy & Security**. Gulir ke bawah sampai bagian **Security**, ada tulisan bahwa "jalantol" diblokir, lalu klik **Open Anyway** dan masukkan password Mac. Langkah ini harus diulang untuk `jalantol-desktop`, jadi cara `xattr -dr` di atas lebih praktis.

> 🔒 **Aturan emas:** lepaskan tanda karantina **hanya** untuk file yang SHA-256-nya sudah kamu cocokkan dengan halaman rilis resmi. Jangan jadikan `xattr -dr` kebiasaan untuk sembarang program dari internet.

---

## 8. Langkah 5: Pindahkan ke folder permanen dan tambahkan ke PATH

### 8.1 Pindahkan

Folder Downloads bukan tempat yang baik untuk program yang dipakai lama. Saya menyarankan:

```text
/Users/nama/Applications/Jalantol
```

Kenapa di situ?

- `~/Applications` adalah folder aplikasi **khusus user kamu**. Tidak butuh password administrator, berbeda dengan `/Applications`.
- Kedua program tetap berdampingan, syarat wajib untuk aplikasi desktop.
- Saat update nanti, kamu cukup menimpa isi satu folder.

```bash
mkdir -p ~/Applications/Jalantol
cp -R Jalantol-0.8.2-macos-arm64/ ~/Applications/Jalantol/
ls ~/Applications/Jalantol
```

Perhatikan garis miring di akhir `Jalantol-0.8.2-macos-arm64/`: artinya yang disalin adalah **isinya**, bukan foldernya.

### 8.2 Tambahkan ke PATH

Supaya cukup mengetik `jalantol` dari folder mana pun, tambahkan foldernya ke **PATH** lewat file `~/.zshrc`, file pengaturan zsh yang dibaca setiap kali Terminal dibuka:

```bash
echo 'export PATH="$HOME/Applications/Jalantol:$PATH"' >> ~/.zshrc
source ~/.zshrc
cd ~
which jalantol
jalantol --version
```

![Terminal: membuat folder ~/Applications/Jalantol, menyalin isi arsip, menambah PATH di ~/.zshrc, lalu which jalantol dan jalantol 0.8.2](images/2026-12-25-install-jalantol-di-mac/04-pindahkan-dan-path.png)

*`which jalantol` menunjukkan program yang dipakai. Kalau yang keluar adalah folder `~/Applications/Jalantol`, PATH sudah benar.*

Perintah `echo ... >> ~/.zshrc` cukup **sekali**. Kalau dijalankan dua kali, barisnya tertulis dua kali. Tidak berbahaya, tapi berantakan. Untuk mengeceknya: `grep Jalantol ~/.zshrc`.

> ℹ️ **Alternatif:** `START-HERE.txt` menyarankan `sudo install ./jalantol /usr/local/bin/jalantol`. Itu juga benar, hanya butuh password administrator dan membuat dua salinan `jalantol` yang harus kamu update bersama. Di Mac yang baru, folder `/usr/local/bin` kadang belum ada. Buat dulu dengan `sudo mkdir -p /usr/local/bin`.

Setelah ini kamu boleh menghapus arsip dan folder hasil ekstrak di Downloads.

---

## 9. Langkah 6: Tes pertama, cek versi

```bash
jalantol --help
```

![Output jalantol --help di Terminal Mac: daftar perintah drive, devices, serve, ls, get, send, sync](images/2026-12-25-install-jalantol-di-mac/05-bantuan.png)

*Kalau muncul daftar perintah seperti ini, instalasi kamu berhasil. Selamat! 🎉*

Daftar perintah di `--help` adalah peta seluruh fitur Jalantol:

- `serve`: membagikan satu folder (Bagian A dan B).
- `devices`: melihat perangkat di jaringan Tailscale kamu.
- `ls`, `get`, `send`: melihat isi, mengunduh, dan mengunggah file ke share di komputer lain.
- `sync`: menyinkronkan seluruh folder.
- `drive`: semua hal tentang Google Drive (Bagian C dan D).

Setiap perintah punya bantuan sendiri, misalnya `jalantol serve --help`.

---

## 10. Bagian A: Berbagi folder lewat browser

### 10.1 Jalankan share

Misalnya kamu punya folder `~/Berbagi` berisi foto dan dokumen. Mode **baca saja** (paling aman):

```bash
jalantol serve ~/Berbagi
```

Supaya orang lain juga bisa **mengunggah** ke folder itu, tambahkan `--write`:

```bash
jalantol serve ~/Berbagi --write
```

![Output jalantol serve di Terminal Mac: read + write, folder /Users/nama/Berbagi, alamat, dan access key contoh](images/2026-12-25-install-jalantol-di-mac/06-serve.png)

*Kunci pada gambar sengaja dibuat sebagai contoh. Kunci milikmu akan acak dan berbeda setiap kali share dijalankan.*

Arti setiap baris:

- **`read + write`**: mode share. Tanpa `--write`, share hanya bisa dibaca.
- **`Folder:`**: folder yang dibagikan.
- **`Open: http://127.0.0.1:7433/`**: alamat yang dibuka di browser. Tanpa `--tailscale`, share hanya bisa dibuka dari Mac ini sendiri.
- **`Access key:`**: **kunci akses**. Perlakukan seperti password. Setiap kali `serve` dijalankan ulang, kuncinya berganti.
- **`Press Ctrl+C to stop.`**: biarkan jendela Terminal ini terbuka selama share dipakai. Tekan **Control+C** untuk berhenti.

### 10.2 Buka di browser

Buka `http://127.0.0.1:7433/` di Safari atau Chrome, tempel access key, lalu klik **Connect**.

![Halaman Open shared folder yang meminta access key](images/2026-12-25-install-jalantol-di-mac/07-browser-minta-kunci.png)

![Daftar isi folder Berbagi di browser: Dokumen, Foto Liburan, Inbox, Video, README.txt](images/2026-12-25-install-jalantol-di-mac/08-browser-daftar-file.png)

*Tampilan share mode baca-tulis, ada tombol **Upload files** dan area drag-and-drop.*

Klik folder untuk masuk, klik file untuk mengunduh, centang beberapa item lalu **Download ZIP** untuk mengunduh sekaligus. Penjelasan lengkap setiap tombol ada di [panduan Windows bagian 10.3](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#103-buka-di-browser), karena halamannya sama persis.

> 🔐 **Soal mode tulis:** `--write` berlaku untuk **seluruh folder yang dibagikan**. Kalau kamu hanya ingin *menerima* kiriman, bagikan folder khusus seperti `~/Berbagi/Inbox`, jangan seluruh folder rumahmu.

---

## 11. Bagian B: Akses dari HP atau laptop lain dengan Tailscale

### 11.1 Pasang Tailscale di Mac

1. Unduh Tailscale untuk Mac dari <https://tailscale.com/download/mac>, install, lalu login.
2. Pasang juga Tailscale di HP atau laptop yang akan mengakses, lalu **login dengan akun yang sama**.

Jalantol mencari alamat Tailscale Mac kamu dengan menjalankan perintah `tailscale ip -4`. Aplikasi Tailscale di Mac **tidak selalu** memasang perintah `tailscale` di Terminal. Cek dulu:

```bash
tailscale ip -4
```

Kalau keluar alamat yang diawali `100.`, aman. 🆕 Rilis 0.8.5 juga mencari CLI itu di dalam `Tailscale.app` dan di folder Homebrew, jadi langkah berikut biasanya tidak perlu lagi. Di 0.8.2 dan 0.8.4, kalau keluar `command not found`, buka menu Tailscale di menu bar dan cari opsi untuk memasang CLI (di versi standalone ada di pengaturannya, namanya bisa sedikit berbeda antar-versi). Kalau tidak ketemu, lewati saja: kamu tetap bisa memberi alamatnya langsung dengan `--bind`, lihat di bawah.

### 11.2 Jalankan share untuk tailnet

```bash
jalantol serve ~/Berbagi --tailscale
```

Tanpa CLI Tailscale, ambil alamat `100.x.y.z` dari menu Tailscale di menu bar, lalu:

```bash
jalantol serve ~/Berbagi --bind 100.x.y.z
```

Baris `Open:` sekarang menampilkan alamat Tailscale, misalnya `http://100.64.0.10:7433/`. Buka alamat persis itu di browser HP (dengan Tailscale aktif), lalu masukkan access key-nya.

> 🧱 **Firewall macOS:** firewall bawaan Mac mati secara default. Kalau kamu menyalakannya (**System Settings → Network → Firewall**), macOS akan bertanya *Do you want the application "jalantol" to accept incoming network connections?* Pilih **Allow**. Karena build ini belum ditandatangani Apple, pertanyaan ini bisa muncul lagi setelah update.

### 11.3 Jangan biarkan Mac tidur

Saat Mac tidur, share ikut berhenti. 🆕 Rilis 0.8.5 menjaga Mac tetap bangun sendiri selama `serve` berjalan: terus-menerus selama Mac tersambung ke charger, dan saat memakai baterai hanya selama share sedang dipakai, ditambah 5 menit. Di 0.8.2 dan 0.8.4, awali perintahnya dengan `caffeinate -i`, alat bawaan macOS yang mencegah Mac tidur **selama perintah itu berjalan**:

```bash
caffeinate -i jalantol serve ~/Berbagi --tailscale
```

Layar tetap boleh mati. Tapi **menutup lid MacBook tetap membuatnya tidur** (kecuali tersambung ke monitor eksternal dan charger), jadi biarkan lid terbuka dan colokkan charger untuk transfer yang lama.

### 11.4 Bonus: transfer dari Terminal Mac

Kalau di komputer lain juga ada share Jalantol, Mac kamu bisa menjadi pihak yang mengambil. Ganti `studio-pc` dengan nama perangkat Tailscale atau alamat `100.x.y.z`-nya:

```bash
jalantol devices
jalantol ls studio-pc
jalantol get studio-pc "Dokumen/catatan-rapat.docx" ~/Downloads/catatan.docx
jalantol sync studio-pc ~/Salinan --dry-run
jalantol sync studio-pc ~/Salinan
```

Secara default `sync` hanya **menambah** file yang belum ada, tidak menimpa, dan **tidak pernah menghapus**. Contoh lengkapnya ada di [sync hasil training ke Windows](2026-12-24-1828-blog-sync-hasil-training-dgx-spark-ke-windows.md). Perintahnya sama di Mac, hanya path-nya bergaya Mac.

---

## 12. Bagian C: Aplikasi desktop di Mac

### 12.1 Membuka aplikasinya

`jalantol-desktop` bukan aplikasi `.app` biasa, jadi tidak muncul di Launchpad. Ada dua cara membukanya:

- **Dari Finder:** buka `~/Applications/Jalantol` (di Finder tekan **⌘ Shift G**, ketik `~/Applications/Jalantol`, lalu **Return**), lalu klik dua kali `jalantol-desktop`. macOS membuka jendela Terminal kecil yang menjalankannya, lalu jendela Jalantol muncul. **Biarkan jendela Terminal itu terbuka.** Boleh di-minimize. Menutupnya ikut menutup aplikasi.
- **Dari Terminal, tanpa jendela yang perlu dijaga:**

  ```bash
  nohup ~/Applications/Jalantol/jalantol-desktop >/dev/null 2>&1 &
  ```

  Setelah itu jendela Terminal boleh ditutup.

> 🆕 **Rilis 0.8.5:** buka saja `Jalantol.app` dengan klik dua kali, seperti aplikasi Mac lainnya. Tidak ada jendela Terminal yang perlu dijaga. Kalau kamu menyeretnya ke Dock, ikonnya tetap di sana.

Kalau yang muncul justru jendela "Not Opened", berarti tanda karantina belum dilepas. Ulangi [Langkah 4](#7-langkah-4-ekstrak-dan-lepaskan-tanda-karantina-gatekeeper) untuk folder `~/Applications/Jalantol`.

Nanti, setelah percobaan pertama berhasil, centang **Launch Jalantol when I sign in** supaya aplikasi berjalan sendiri setiap kamu login ke Mac.

### 12.2 Tab Drive backup

![Aplikasi desktop Jalantol di Mac, tab Drive backup: langkah hubungkan Google Drive dan pilih folder, nama perangkat mac](images/2026-12-25-install-jalantol-di-mac/09-desktop-setup-awal.png)

*Layar setup awal. Nama perangkat otomatis terisi `mac`. Ganti dengan nama yang unik dan **stabil**, misalnya `macbook-budi`.*

1. Klik **Connect Google Drive** lalu pilih file OAuth JSON (cara membuatnya di [panduan Windows bagian 12.2](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#122-membuat-oauth-client-di-google-cloud-sekali-saja)), atau seret file JSON ke kotak bergaris. Browser terbuka untuk login Google.
2. Isi **Device name**, lalu klik **Browse** untuk **Backup source** dan **Restore destination**. Folder restore **tidak boleh berada di dalam** folder sumber.
3. Klik **Open dashboard →**.

![Setup yang sudah terisi: sign-in tersimpan, nama perangkat macbook-nama, folder sumber dan folder restore di /Users/nama](images/2026-12-25-install-jalantol-di-mac/10-desktop-setup-terisi.png)

*Setup lengkap. Status di kanan atas menjadi **Sign-in saved**, dan tombol **Open dashboard** menyala.*

Dashboard-nya sama persis dengan di Windows. Lanjutkan dari [panduan Windows bagian 12.4](2026-12-24-1506-blog-cara-install-jalantol-di-windows.md#124-mengenal-dashboard): backup pertama dengan folder kecil, lalu **wajib uji restore**.

Yang khas Mac:

- **Keychain.** Jalantol menyimpan kunci vault lokalnya di **macOS Keychain**. Saat pertama kali, macOS bisa bertanya apakah `jalantol` boleh memakai Keychain. Masukkan password Mac dan pilih **Always Allow**. Karena build ini belum ditandatangani Apple, pertanyaan itu bisa muncul lagi setelah update.
- **Izin untuk aksi sensitif.** Membuka kunci dashboard, mengekspor recovery kit, menampilkan recovery code, dan aksi sensitif lainnya meminta jendela izin macOS berjudul **Authorize Jalantol**. Masukkan password akun **administrator** Mac. Kalau dibatalkan, aksinya tidak dijalankan. 🆕 Rilis 0.8.5 memakai **Touch ID** atau password akunmu sendiri, jadi akun Mac biasa (bukan administrator) juga bisa. Jendelanya juga menyebut aksi yang diminta, misalnya *"jalantol" is trying to export the recovery kit*. Sebagian aksi bisa diminta dari perangkat lain lewat dashboard, jadi baca dulu sebelum menyetujui.
- **Menu bar, bukan tray.** Menutup jendela tidak menghentikan backup. Ikon Jalantol ada di **menu bar** di kanan atas layar. Untuk benar-benar berhenti, klik ikon itu → **Quit and stop agent**.
- **Folder data** ada di `~/Library/Application Support/.jalantol/Drive`. Folder `Library` tersembunyi di Finder. Buka dengan **⌘ Shift G** lalu ketik path-nya.

### 12.3 Tab Share a folder

Tidak mau berurusan dengan Terminal? Tab **Share a folder** melakukan hal yang sama dengan `jalantol serve`.

![Tab Share a folder di Mac: folder /Users/nama/Berbagi dipilih, Tailscale dan uploads dicentang](images/2026-12-25-install-jalantol-di-mac/11-desktop-share-pilih-folder.png)

*Pilih folder dengan **Browse**, centang **Reachable from my Tailscale devices** untuk HP dan laptop lain, dan centang **Allow uploads and replacements** hanya kalau mau menerima file.*

![Share yang sedang berjalan: alamat contoh 100.64.0.10:7433, access key tersembunyi, tombol Stop sharing](images/2026-12-25-install-jalantol-di-mac/12-desktop-share-berjalan.png)

*Setelah **Start sharing →**, alamat dan access key langsung tersedia dengan tombol **Copy**. Alamat di gambar hanya contoh.*

Selama share aktif, aplikasi mencegah Mac tidur (memakai `caffeinate` bawaan macOS), tetapi **menutup lid tetap membuat MacBook tidur**. Ada juga kunci otomatis setelah 15 menit tidak dipakai. Klik **Unlock** dan masukkan password Mac untuk melihat key lagi. Penjelasan lengkapnya ada di [Bagikan Folder dalam Dua Klik](2026-12-25-0230-blog-bagikan-folder-dua-klik-aplikasi-desktop.md).

> 💡 **Centang Tailscale tapi muncul error "install the tailscale CLI"?** Aplikasi desktop memakai perintah `tailscale` yang sama dengan Terminal. Pasang CLI-nya seperti di [bagian 11.1](#111-pasang-tailscale-di-mac).

---

## 13. Bagian D: Backup Google Drive lewat Terminal

Semua fitur aplikasi desktop juga ada di `jalantol`:

```bash
jalantol drive login ~/Documents/client_secret_xxxx.apps.googleusercontent.com.json
jalantol drive run ~/Documents/Penting --device macbook-nama --restore-dir ~/Jalantol-Restores --open --tray
```

- `drive login` membuka browser untuk login Google, sekali per Mac.
- `drive run` menjalankan agent backup. `--open` langsung membuka dashboard, dan `--tray` menambahkan ikon di menu bar.
- Terminal mencetak alamat dashboard (default `127.0.0.1:7440`) dan **owner key** untuk login di browser.

**Control+C** menghentikan agent dengan aman. `jalantol drive run --help` menampilkan semua opsi.

> 🔑 **Simpan file OAuth JSON di luar folder yang di-backup**, misalnya `~/Documents/private/`, dan jangan kirim ke siapa pun. Untuk enkripsi, recovery kit, dan memulihkan semuanya di Mac baru, baca [Backup Google Drive dan restore setelah laptop hilang](2026-12-24-2047-blog-backup-google-drive-dan-restore-setelah-laptop-hilang.md).

**Bonus Finder:** script `scripts/desktop-drive.py` di repository bisa menambahkan *Quick Action* di Finder dan login item untuk agent. Script ini hanya bekerja kalau dijalankan secara eksplisit, dan tidak pernah menyimpan kunci:

```bash
python3 scripts/desktop-drive.py ~/Applications/Jalantol/jalantol ~/Documents/Penting --restore ~/Jalantol-Restores --startup --finder
```

---

## 14. Sync otomatis dengan Keychain dan launchd (mulai 0.8.4)

> 🆕 Bagian ini butuh **Jalantol 0.8.4** atau lebih baru. Di 0.8.2, `key` dan `--schedule` belum ada.

Kalau Mac kamu rutin mengambil folder dari komputer lain, simpan key share-nya sekali di **macOS Keychain**, lalu jadwalkan sync-nya. Pakai **alamat `100.x` komputer itu**, bukan namanya:

```bash
jalantol key save 100.64.0.11
jalantol sync 100.64.0.11 ~/Salinan --schedule 1h
jalantol sync 100.64.0.11 ~/Salinan --schedule-status
```

> ⚠️ **Kenapa bukan nama seperti `studio-pc`?** Jadwal dijalankan oleh launchd, yang tidak mengenal folder tempat perintah `tailscale` terpasang, padahal nama perangkat dicari lewat perintah itu. Di 0.8.4, sync terjadwal dengan nama perangkat akan gagal setiap kali. 🆕 Rilis 0.8.5 menemukan `tailscale` sendiri, jadi nama perangkat juga bisa dipakai.

- `key save` menanyakan key (tidak tampil saat diketik), mencobanya ke share, lalu menyimpannya di Keychain. `ls`, `get`, `send`, dan `sync` memakainya otomatis.
- `--schedule 1h` memasang **launchd agent** di `~/Library/LaunchAgents`, yang berjalan selama kamu login ke Mac. Log-nya ada di `~/Library/Application Support/jalantol/logs`.
- `jalantol schedules` menampilkan semua jadwal, `--unschedule` menghapus jadwal, dan `jalantol key forget 100.64.0.11` menghapus key dari Keychain.

---

## 15. Update ke versi baru

Karena Jalantol portable, update berarti **mengganti dua file** di `~/Applications/Jalantol`:

1. **Kalau memakai Drive:** selesaikan atau pause transfer, lalu **ekspor recovery kit** dengan versi lama dari menu **Recovery**.
2. **Hentikan Jalantol:** ikon di menu bar → **Quit and stop agent**, dan tekan Control+C di setiap Terminal yang menjalankan `serve`.
3. **Cadangkan folder state** `~/Library/Application Support/.jalantol/Drive` dengan menyalin seluruh isinya ke tempat lain, saat Jalantol sudah berhenti.
4. Unduh arsip versi baru, **cek SHA-256-nya** ([Langkah 3](#6-langkah-3-pastikan-file-unduhan-asli-cek-sha-256)), ekstrak, dan **lepaskan tanda karantinanya** ([Langkah 4](#7-langkah-4-ekstrak-dan-lepaskan-tanda-karantina-gatekeeper)).
5. Timpa isi folder lama:

   ```bash
   cp -R ~/Downloads/Jalantol-X.Y.Z-macos-arm64/ ~/Applications/Jalantol/
   jalantol --version
   ```

6. Jalankan lagi dengan **nama perangkat, folder sumber, folder restore, akun Google, dan pengaturan enkripsi yang sama**, lalu uji upload dan restore kecil.

> 🆕 **Dari 0.8.4 atau sebelumnya ke rilis sesudahnya:** nama arsipnya menjadi `macos-universal`, dan folder barunya berisi `Jalantol.app`. Setelah langkah 5, **hapus file lama `jalantol-desktop`** dari folder itu, lalu buka `Jalantol.app` sekali. Kalau *Launch Jalantol when I sign in* aktif, sejak itu yang dibuka saat login adalah aplikasi baru, bukan `jalantol-desktop` lama.
>
> ```bash
> rm ~/Applications/Jalantol/jalantol-desktop
> open ~/Applications/Jalantol/Jalantol.app
> ```

PATH tidak perlu diubah. Baca catatan rilis dan bagian *Upgrading* di `Guide/README.md` sebelum update, karena beberapa versi punya langkah khusus.

---

## 16. Cara uninstall yang bersih

1. **Hentikan Jalantol:** menu bar → **Quit and stop agent**, dan hentikan semua `serve`.
2. **Matikan launch at sign-in:** hilangkan centangnya di aplikasi desktop. Kalau memakai `scripts/desktop-drive.py`, jalankan ulang dengan `--uninstall`. Kalau memakai 0.8.4, hapus jadwal sync dengan `--unschedule` dan key dengan `jalantol key forget`.
3. **(Opsional) Logout Google:** `jalantol drive logout`.
4. **Hapus folder program:**

   ```bash
   rm -r ~/Applications/Jalantol
   ```

5. **Hapus baris PATH:** buka `~/.zshrc` dengan `open -e ~/.zshrc`, hapus baris yang berisi `Applications/Jalantol`, lalu simpan.
6. **(Opsional, hati-hati!) Hapus data lokal:** `~/Library/Application Support/.jalantol`. Folder ini berisi katalog backup. **Kalau masih ingin me-restore backup lama, simpan dulu salinannya beserta semua kuncimu**, atau pastikan kamu punya recovery kit.
7. **(Opsional) Cabut akses Google:** buka <https://myaccount.google.com/permissions>, lalu hapus aplikasi OAuth buatanmu.

File yang sudah ter-upload ke Google Drive **tetap aman** di folder `Jalantol` di Drive kamu.

---

## 17. Troubleshooting: masalah yang sering ditanyakan

| Gejala | Penyebab dan solusi |
| --- | --- |
| Jendela **"jalantol" Not Opened** atau *cannot be opened because Apple cannot check it* | Tanda karantina masih ada. Cek SHA-256, lalu `xattr -dr com.apple.quarantine ~/Applications/Jalantol` ([Langkah 4](#7-langkah-4-ekstrak-dan-lepaskan-tanda-karantina-gatekeeper)). |
| `zsh: command not found: jalantol` | PATH belum terbaca. Buka jendela Terminal baru, atau jalankan `source ~/.zshrc`. Cek dengan `grep Jalantol ~/.zshrc`. |
| `zsh: permission denied: ./jalantol` | Izin eksekusi hilang, biasanya karena file disalin lewat aplikasi lain. Jalankan `chmod +x ~/Applications/Jalantol/jalantol ~/Applications/Jalantol/jalantol-desktop`. |
| `bad CPU type in executable` | Mac kamu Intel, sedangkan rilisnya untuk Apple silicon. Pakai arsip `macos-universal` dari rilis 0.8.5, atau bangun dari source (lihat bagian 2). |
| `shasum` menjawab `FAILED` atau file `.tar.gz` tidak ada | Unduhan terputus, atau Safari sudah membuka arsipnya. Matikan *Open "safe" files after downloading*, lalu unduh ulang. |
| Aplikasi desktop menulis *Place the Jalantol agent executable next to the desktop app* | `jalantol` dan `jalantol-desktop` tidak satu folder. Salin keduanya ke `~/Applications/Jalantol`. |
| Aplikasi desktop ikut tertutup | Jendela Terminal yang menjalankannya ditutup. Buka dengan `nohup` ([bagian 12.1](#121-membuka-aplikasinya)) atau centang *Launch Jalantol when I sign in*. |
| `install the tailscale CLI or specify --bind` | Perintah `tailscale` belum ada di Terminal. Pasang CLI-nya, atau pakai `--bind 100.x.y.z` ([bagian 11](#11-bagian-b-akses-dari-hp-atau-laptop-lain-dengan-tailscale)). Rilis 0.8.5 juga mencarinya di dalam `Tailscale.app`. |
| Sync terjadwal gagal, padahal sync biasa jalan | Di 0.8.4, jadwal tidak menemukan `tailscale` untuk mencari nama perangkat. Jadwalkan dengan alamat `100.x` ([bagian 14](#14-sync-otomatis-dengan-keychain-dan-launchd-mulai-084)). |
| HP tidak bisa membuka alamatnya | Pastikan Tailscale aktif di **kedua** perangkat dengan akun yang sama, Mac tidak tidur (lid terbuka), Terminal `serve` masih jalan, dan firewall macOS mengizinkan `jalantol`. |
| "Invalid key" | Key berganti setiap kali `serve` dijalankan ulang. Salin key terbaru dari Terminal. |
| macOS terus menanyakan izin Keychain | Normal setelah update, karena build belum ditandatangani Apple. Pilih **Always Allow**. |
| Port 7433 atau 7440 sudah dipakai | Pakai port lain, misalnya `--port 7434`. |

Masih buntu? Buka Issue di GitHub. Sertakan **versi Jalantol** (`jalantol --version`), **versi macOS** (`sw_vers`), **perintah yang kamu jalankan**, dan **pesan error lengkap**. Tolong **hapus access key, owner key, isi file OAuth JSON, dan kunci apa pun** sebelum memposting.

---

## 18. Penutup

Selamat! Kalau kamu mengikuti sampai sini, kamu sudah:

- ✅ memastikan Mac kamu Apple silicon dan mengunduh arsip yang tepat,
- ✅ **memverifikasi keasliannya** dengan `shasum`,
- ✅ memahami Gatekeeper dan melepaskan tanda karantina dengan aman,
- ✅ menaruh Jalantol di `~/Applications/Jalantol` dan menambahkannya ke PATH,
- ✅ membagikan folder ke browser, lokal maupun lewat Tailscale,
- ✅ membuka aplikasi desktop untuk backup Google Drive dan berbagi folder.

Pesan terakhir dari saya sebagai pengembang: **selalu mulai dengan folder kecil, uji restore, dan simpan salinan independen** untuk data yang benar-benar penting. Jangan jadikan satu aplikasi apa pun, termasuk buatan kami, sebagai satu-satunya salinan datamu.

Kalau ada langkah yang membingungkan di Mac kamu, kabari kami lewat Issues supaya artikel ini bisa terus diperbaiki. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Ditulis untuk Jalantol 0.8.2 di Mac Apple silicon; bagian 🆕 untuk 0.8.4 dan rilis sesudahnya. Screenshot terminal adalah output asli arsip rilis `Jalantol-0.8.2-macos-arm64.tar.gz` dari GitHub, dijalankan di Mac Apple silicon dalam folder rumah sementara, lalu dirender ulang dengan gaya jendela Terminal; nama user dan folder ditampilkan sebagai `nama` dan `/Users/nama`. Tanda karantina pada arsip dipasang oleh script, sama seperti yang dipasang Safari saat mengunduh. Share dan halaman browser berasal dari build rilis yang sama, dengan data contoh di `127.0.0.1`, dan port ditampilkan sebagai 7433. Screenshot aplikasi desktop adalah halaman aplikasi itu sendiri (dari tag v0.8.2) dengan keadaan aplikasi simulasi, dibingkai jendela Mac; alamat Tailscale dan key di dalamnya contoh. Jendela "Not Opened", Privacy & Security, Keychain, dan izin firewall dijelaskan dengan teks dan tidak difoto. Screenshot dibuat dengan `scripts/docs/mac-install-shots.cjs`.*
