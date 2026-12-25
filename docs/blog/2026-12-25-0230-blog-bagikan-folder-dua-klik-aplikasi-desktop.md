---
title: "Bagikan Folder dalam Dua Klik: Aplikasi Desktop Jalantol untuk yang Tidak Suka Terminal"
date: 2026-12-25 02:30
author: Tim pengembang Jalantol
version: Jalantol 0.8.2 (satu fitur butuh 0.8.5)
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
3. [Buka dari HP](#3-buka-dari-hp)
4. [Jendela ditutup, share tetap jalan](#4-jendela-ditutup-share-tetap-jalan)
5. [Penjaga keamanannya](#5-penjaga-keamanannya)
6. [Kunci yang tetap (mulai 0.8.5)](#6-kunci-yang-tetap-mulai-085)
7. [Troubleshooting](#7-troubleshooting)

---

## 1. Yang perlu disiapkan

- **Jalantol 0.8.0 atau lebih baru** dari [halaman rilis](https://github.com/gungunfebrianza/jalantol/releases/latest), untuk Windows, macOS (Apple silicon), atau Linux x64. Di Mac, ikuti [panduan install Mac](2026-12-25-0751-blog-cara-install-jalantol-di-mac.md) supaya Gatekeeper tidak menolaknya. Di DGX Spark (ARM64), aplikasi desktop di rilis 0.8.2 belum ada, jadi [bangun dari source](2026-12-24-2320-blog-cara-install-jalantol-di-dgx-spark.md#5-jalur-b-bangun-dari-source-lengkap-dengan-aplikasi-desktop).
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

![Tab Share a folder: folder foto-liburan terpilih, akses Tailscale dicentang, tombol Start sharing](images/2026-12-25-bagikan-folder-dua-klik/01-pilih-folder.png)

*Aplikasi mengingat folder dan pilihan terakhir. Jadi lain kali cukup satu klik.*

1. **Browse**, lalu pilih folder.
2. **Start sharing →**

Sebelum klik kedua, perhatikan centangnya:

| Pilihan | Kalau dicentang |
| --- | --- |
| **Reachable from my Tailscale devices** | Perangkat lain di tailnet bisa membuka. Kalau tidak, hanya komputer ini. |
| **Allow uploads and replacements** | Pemegang key bisa menambah file, dan menimpanya lewat `sync`. |
| **Keep the same access key next time** | Key tidak berganti setiap kali share dimulai (0.8.5). |

> 💡 Mau menerima kiriman saja? Buat folder kosong khusus, misalnya `Kiriman`, lalu bagikan folder itu dengan izin unggah.

Aplikasi menolak membagikan seluruh drive dan folder data Jalantol sendiri.

![Share berjalan: alamat, access key tersembunyi, dan tombol Stop sharing](images/2026-12-25-bagikan-folder-dua-klik/02-sedang-berbagi.png)

*Kirim alamat dan key lewat jalur terpisah. Key tersembunyi sampai kamu klik **Show**, dan bisa disalin tanpa ditampilkan.*

---

## 3. Buka dari HP

```mermaid
sequenceDiagram
    participant K as Komputer
    participant H as HP
    K->>K: Start sharing
    K-->>H: kamu kirim alamat dan key
    H->>K: buka alamat di browser, masukkan key
    K-->>H: daftar file
    H->>K: unduh ZIP atau unggah foto
    K->>K: Stop sharing, key tidak berlaku lagi
```

Buka alamatnya di browser HP, tempel key, dan isi folder langsung tampil. Tidak ada aplikasi yang perlu dipasang.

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

## 6. Kunci yang tetap (mulai 0.8.5)

Kalau ada perangkat yang `sync` terjadwal ke folder ini, key yang berganti akan memutusnya. Centang **Keep the same access key next time**. Key disimpan di penyimpanan kredensial komputer. Hilangkan centangnya untuk memensiunkan key itu.

Fitur ini ada di Jalantol 0.8.5, yang bisa diunduh dari [halaman rilis](https://github.com/gungunfebrianza/jalantol/releases/latest).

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

*Tentang screenshot: tiga gambar aplikasi desktop adalah halaman antarmuka asli (`web/drive/share.html`) yang dirender di browser dengan data contoh, bukan tangkapan jendela aplikasi. Gambar HP berasal dari share demo di `127.0.0.1` pada lebar layar ponsel, berisi gambar buatan, dengan alamat diganti `100.64.0.10:7433`. Alur pilih folder lalu Start sharing juga dicoba di aplikasi desktop asli pada DGX Spark, hanya untuk komputer itu sendiri. Akses dari HP sungguhan, menu tray, dan penguncian tidak diuji untuk artikel ini; penjelasannya mengikuti kode dan dokumentasi proyek.*
