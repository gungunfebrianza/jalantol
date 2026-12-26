---
title: "Bagikan Folder dalam Dua Klik: Aplikasi Desktop Jalantol untuk yang Tidak Suka Terminal"
date: 2026-12-25 02:30
author: Tim pengembang Jalantol
version: Jalantol 0.8.6 (fitur 🆕 untuk tampilan Desktop terbaru di main)
tags: [tutorial, pemula, desktop, berbagi-folder, tailscale]
---

# Bagikan Folder dalam Dua Klik: Aplikasi Desktop Jalantol untuk yang Tidak Suka Terminal

Halo teman-teman komunitas! 👋

Panduan-panduan sebelumnya banyak memakai perintah. Wajar kalau ada yang bilang, *"Kak, saya cuma mau kirim foto ke HP, kok harus buka terminal?"*

Tidak harus. Aplikasi `jalantol-desktop` bisa membagikan folder tanpa satu perintah pun. **Pilih folder, klik Start sharing**, selesai. HP atau laptop lain cukup membukanya di browser.

---

## Daftar isi

1. [Yang perlu disiapkan](#1-yang-perlu-disiapkan)
2. [Dua klik](#2-dua-klik)
3. [Buka dari HP (lewat QR Code)](#3-buka-dari-hp-lewat-qr-code)
4. [Jendela ditutup, share tetap jalan](#4-jendela-ditutup-share-tetap-jalan)
5. [Penjaga keamanannya](#5-penjaga-keamanannya)
6. [Kunci tetap, jalan otomatis saat login, dan bentrok CLI service](#6-kunci-tetap-jalan-otomatis-saat-login-dan-bentrok-cli-service)
7. [Troubleshooting](#7-troubleshooting)

---

## 1. Yang perlu disiapkan

- **Jalantol 0.8.6** dari [halaman rilis](https://github.com/gungunfebrianza/jalantol/releases/latest), tersedia untuk **Windows**, **macOS (Apple silicon & Intel)**, **Linux x64**, dan **Linux ARM64 (DGX Spark)** — semuanya kini sudah menyertakan aplikasi desktop (`jalantol-desktop` / `Jalantol.app`). Di Mac, ikuti [panduan install Mac](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md) supaya Gatekeeper tidak menolaknya.
- File `jalantol` dan `jalantol-desktop` **di folder yang sama**.
- [Tailscale](https://tailscale.com/) di komputer dan di HP, login dengan akun yang sama. Hanya perlu kalau mau diakses dari perangkat lain.

```mermaid
flowchart LR
    A["Komputer<br/>jalantol-desktop"] -- "Tailscale (terenkripsi)" --> B["HP<br/>browser"]
    A -- "Tailscale (terenkripsi)" --> C["Laptop lain<br/>browser"]
```

Folder kamu **tidak** dibuka ke internet publik.

---

## 2. Dua klik

Buka `jalantol-desktop`, lalu pilih tab **Share a folder**.

![Tab Share a folder: folder D:\foto-liburan terpilih, akses Tailscale, key tetap, lanjut otomatis saat start, dan Launch Jalantol when I sign in dicentang](images/2026-12-25-bagikan-folder-dua-klik/01-pilih-folder.png)

*Aplikasi mengingat folder dan pilihan terakhir. Jadi lain kali cukup satu klik.*

1. **Browse**, lalu pilih folder.
2. **Start sharing →**

Sebelum klik kedua, perhatikan centangnya:

| Pilihan | Kalau dicentang |
| --- | --- |
| **Reachable from my Tailscale devices** | Perangkat lain di tailnet bisa membuka. Kalau tidak, hanya komputer ini. |
| **Allow uploads and replacements** | Pemegang key bisa menambah file, dan menimpanya lewat `sync`. |
| **Keep the same access key next time** | Key tidak berganti setiap kali share dimulai (mulai 0.8.5), disimpan di credential store OS. |
| **Share this folder again when Jalantol starts** | Share otomatis menyala lagi saat aplikasi dibuka kembali dengan key yang sama. |
| **Launch Jalantol when I sign in** 🆕 | Jalantol otomatis berjalan saat login OS — tidak perlu pindah tab ke *Drive backup* lagi untuk mengaktifkannya. |

> 💡 Mau menerima kiriman saja? Buat folder kosong khusus, misalnya `Kiriman`, lalu bagikan folder itu dengan izin unggah. Untuk sinkronisasi folder dua arah tanpa terminal, ada juga tab **Sync a folder** di sebelah kanan — panduannya di [Sync Dua Arah Mac dan Windows](2026-12-25-1030-blog-sync-dua-arah-mac-dan-windows.md).

Aplikasi menolak membagikan seluruh drive dan folder data Jalantol sendiri.

![Share berjalan dengan QR code offline terbuka untuk alamat http://100.64.0.10:7433/, access key tersembunyi, tombol Show/Copy, dan Stop sharing](images/2026-12-25-bagikan-folder-dua-klik/02-sedang-berbagi-qr.png)

*🆕 Klik tombol **QR** untuk menampilkan QR code offline khusus **alamat URL** saja — langsung scan dari kamera HP tanpa mengetik `100.64.0.10:7433`. Access key **sengaja tidak dimasukkan ke QR**; kirim key secara terpisah, dan klik **Copy** untuk menyalinnya tanpa harus menampilkannya di layar.*

---

## 3. Buka dari HP (lewat QR Code)

```mermaid
sequenceDiagram
    participant K as Komputer
    participant H as HP
    K->>K: Start sharing -> klik QR
    H->>K: scan QR (buka alamat URL saja)
    K-->>H: kamu kirim access key lewat jalur terpisah
    H->>K: tempel key di browser HP
    K-->>H: daftar file
    H->>K: unduh ZIP atau unggah foto
    K->>K: Stop sharing, key tidak berlaku lagi
```

Scan QR code (atau ketik alamatnya) di browser HP, tempel key, dan isi folder langsung tampil. Tidak ada aplikasi yang perlu dipasang. QR code dibuat 100% offline di dalam aplikasi dan langsung dibersihkan saat aplikasi terkunci.

![Browser HP: dua foto dicentang, muncul tombol Download ZIP](images/2026-12-25-bagikan-folder-dua-klik/04-hp-pilih-file.png)

*Centang beberapa file, lalu **Download ZIP**.*

![Browser HP menampilkan Uploaded 1 of 1](images/2026-12-25-bagikan-folder-dua-klik/05-hp-unggah.png)

*Tombol **Upload files** hanya muncul kalau izin unggah dicentang.*

---

## 4. Jendela ditutup, share tetap jalan

Menutup jendela **tidak** menghentikan share. Aplikasi pindah ke ikon tray. Di menunya ada:

- **Open Jalantol**, untuk membuka jendelanya lagi.
- **Stop sharing foto-liburan (read only)**, yang bertanya dulu sebelum menghentikan.
- **Quit and stop agent**, untuk keluar sekaligus.

Saat dihentikan, transfer yang sedang berjalan diberi kesempatan selesai, dan key lama tidak berlaku lagi (kecuali kamu memilih key tetap).

Selama berbagi, komputer **tidak tidur**, juga saat memakai baterai. Layar boleh mati. Menutup tutup laptop masih bisa menidurkannya.

---

## 5. Penjaga keamanannya

![Layar terkunci: foto-liburan masih dibagikan, tombol Unlock dan Stop sharing](images/2026-12-25-bagikan-folder-dua-klik/03-terkunci.png)

- Setelah **15 menit tanpa input** di aplikasi (atau batas yang kamu atur di dashboard Drive), Jalantol **terkunci**. Alamat dan key disembunyikan sampai kamu membuka kunci dengan login komputer.
- Saat terkunci, **Stop sharing** tetap bisa diklik.
- Key disembunyikan lagi setiap jendela kehilangan fokus.
- Di Linux, membuka kunci butuh polkit policy, dipasang sekali: `sudo install -m 0644 org.jalantol.policy /usr/share/polkit-1/actions/org.jalantol.policy`. Ini satu-satunya perintah di artikel ini.

---

## 6. Kunci tetap, jalan otomatis saat login, dan bentrok CLI service

Kalau ada perangkat yang `sync` terjadwal ke folder ini, key yang berganti akan memutusnya. Centang **Keep the same access key next time** (key disimpan di penyimpanan kredensial OS) dan **Share this folder again when Jalantol starts** bersama **Launch Jalantol when I sign in**. Hilangkan centang *Keep the same access key* untuk memensiunkan key lama.

🆕 **Mendeteksi CLI service yang bentrok di port 7433:** Kalau sebelumnya kamu pernah memasang share latar belakang lewat terminal (`jalantol service install`), halaman **Share a folder** otomatis mendeteksinya (`jalantol service list --json`) dan menawarkan tombol **Uninstall CLI service** (dengan dialog konfirmasi) supaya tidak terjadi bentrok port:

![Tab Share a folder menampilkan peringatan kuning bahwa CLI share service (share) terkonfigurasi untuk D:\Dokumen di port 7433 beserta tombol Uninstall CLI service](images/2026-12-25-bagikan-folder-dua-klik/06-konflik-cli-service.png)

*Peringatan ini juga ikut disembunyikan saat aplikasi terkunci.*

---

## 7. Troubleshooting

| Gejala | Coba ini |
| --- | --- |
| HP tidak bisa membuka alamat | Centang **Reachable from my Tailscale devices**, dan pastikan Tailscale aktif di HP. |
| Windows: perangkat lain tetap gagal | Izinkan `jalantol.exe` di Windows Firewall untuk jaringan **private**. |
| "Could not start the share" | Cek Tailscale tersambung. |
| Alamat memakai port selain 7433 | Port 7433 sedang dipakai program lain, jadi Jalantol memilih port kosong. Pakai alamat yang tampil. |
| Key ditolak | Share sudah dimulai ulang. Salin key yang baru. |

---

Itu saja. Selamat berbagi, dan jangan lupa **Stop sharing** kalau sudah selesai. Sampai jumpa di jalan tol berikutnya! 🛣️

---

*Diperbarui untuk Jalantol 0.8.6 (dengan pratinjau QR offline, opsi startup, dan deteksi CLI service yang ditandai 🆕). Gambar aplikasi desktop (`01`, `02-qr`, `03`, `06`) adalah halaman antarmuka asli (`web/drive/share.html`, `qr.js`, `share.js`) yang dirender lewat `scripts/docs/multi-device-shots.cjs` dengan data contoh. Gambar HP (`04`, `05`) berasal dari share demo di `127.0.0.1` pada lebar layar ponsel, berisi gambar buatan, dengan alamat diganti `100.64.0.10:7433`.*
