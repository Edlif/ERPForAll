---
schema: 1
id: user/inventory-quality-and-delivery
title: "Kontrol Kualitas, Armada Kendaraan, Kurir Pengiriman, dan Barcode"
description: "Mengatur Quality Control Points dan Tim Kualitas, mengelola Quality Checks dan Quality Alerts, memelihara Armada Kendaraan dan opsi pengiriman, serta memakai barcode di gudang."
audience: "functional"
kind: "task"
module: "quality_control"
version: "next"
lang: "id"
source_hash: "2ab0f2d5316b65f48b76ef9be05e254a8ec362241445f6ad4234b915865e55b5"
models: []
rpc: []
spec_ids: []
---
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Kontrol Kualitas, Armada Kendaraan, Kurir Pengiriman, dan Barcode

ERPForAll mengintegrasikan **Kontrol Kualitas (Quality Control)**, manajemen **Armada Kendaraan (Fleet)**, **Kurir Pengiriman**, dan nomenklatur **Barcode** langsung di dalam **Inventory** sehingga inspeksi, pengiriman, dan pemindaian terhubung erat dengan operasi gudang.

<a id="quality-control-setup"></a>
## Mengatur Tim Kualitas dan Quality Control Points

1. **Quality Teams** (**Inventory → More → Configuration → Quality Teams**): Buat tim penanggung jawab QA (misalnya *Main Quality Team*) yang menangani inspeksi dan peringatan kualitas.
2. **Quality Control Points (QCP)** (**Inventory → More → Configuration → Quality Control Points**): Tentukan pemicu inspeksi otomatis dengan memilih:
   * **Products** atau **Product Categories** yang diperiksa.
   * Pilih **Operation Type** yang memicu pemeriksaan otomatis, misalnya *Receiving* atau *Deliveries*. Kosongkan untuk memeriksa semua jenis transfer.
   * **Control Type**: *Pass - Fail*, *Instructions*, atau *Measure* (dengan rentang toleransi).
   * **Team** serta instruksi pemeriksaan.

Sistem membuat pemeriksaan saat transfer dikonfirmasi. Backorder memiliki pemeriksaan sendiri untuk barang yang tiba kemudian. Jika Anda menambahkan titik kontrol ketika transfer sudah terbuka, klik **Validate** untuk membuat dan membuka pemeriksaan yang belum ada. Catat hasilnya lalu validasi ulang transfer.

Penjualan dan pengembalian di kasir, posting produksi serta paket produk membuat dan menyelesaikan transfer stok dalam satu langkah. Titik kontrol transfer tidak berlaku karena tidak ada jeda untuk pemeriksaan. Produksi memiliki pemeriksaan sendiri.

<a id="quality-checks-and-alerts"></a>
## Menjalankan Quality Checks dan Quality Alerts

<a id="quality-checks"></a>
### Pemeriksaan Kualitas (Quality Checks)
1. Buka **Inventory → Operations → Quality Checks**. Strip dasbor di bagian atas menampilkan kartu ikon berkode warna untuk inspeksi **To Do**, **Passed**, dan **Failed**—klik kartu mana saja untuk menyaring seketika.
2. Buka satu pemeriksaan (misalnya `QC-2026-0003`) untuk melihat produk, referensi transfer, lot, dan instruksi pemeriksaan, lalu klik **Pass** atau **Fail** untuk mencatat hasil inspeksi.
3. Untuk pemeriksaan *Measure*, masukkan hasil ukur lalu klik **Check Measurement**. Nilai toleransi menentukan hasil sehingga tombol **Pass** tidak tersedia. Hanya manajer persediaan yang boleh mengubah jenis atau toleransi dari titik kontrol.

![Daftar Quality Checks menampilkan seluruh inspeksi gudang terjadwal maupun selesai beserta produk, tim, dan statusnya.](../../../assets/user-manual/inventory/quality-checks.webp)

<a id="release-a-failed-transfer-inspection"></a>
### Melepas penahanan transfer setelah pemeriksaan gagal

Jika pemeriksaan gagal, sistem menahan transfer. Manajer persediaan mencatat tindakan perbaikan di **Release Justification**, lalu memilih **Release Quality Hold**. Secara bawaan, sistem langsung mencatat manajer dan waktu pelepasan. Transfer tetap harus lolos validasi seperti biasa.

Untuk mewajibkan persetujuan orang kedua, administrator memilih **Inventory → More → Configuration → Settings → Quality hold reviews → Install My approvals**. Di **General Settings → Send new submissions to My approvals**, aktifkan **Failed transfer inspection releases** untuk perusahaan yang dituju. Tetapkan manajer persediaan lain di perusahaan itu. Petugas pemeriksa dan manajer yang mengajukan pelepasan tidak boleh menyetujuinya.

1. Manajer mengajukan pelepasan beserta alasannya. Status **Hold** berubah menjadi **Pending review**. Barang tetap ditahan.
2. Manajer persediaan lain memeriksa hasil inspeksi, transfer, produk, lot dan usulan perbaikan. Pilih **Approve Release** di formulir pemeriksaan atau buka **Activities → My approvals**. Gunakan **Open document** untuk memeriksa bukti sebelum memilih **Approve** atau **Decline**. Penolakan wajib disertai alasan.
3. **Release History** menampilkan riwayat pengajuan dan keputusan. Manajer yang berwenang dapat menarik pengajuan melalui **Withdraw Release**. Setelah penarikan atau penolakan, perbaiki alasan pelepasan lalu ajukan kembali. Riwayat setiap pengajuan tetap tersimpan.

Tingkatkan `quality_control` ke versi 1.4 bersamaan dengan `approvals` ke versi 1.7 jika terpasang. Pengaturan baru ini awalnya nonaktif. Pelepasan terdahulu dan inspeksi produksi tetap berlaku seperti semula. Jika Anda menonaktifkan tinjauan, perubahan hanya berlaku untuk pengajuan baru. Selesaikan atau tarik pengajuan yang tertunda sebelum menghapus layanan persetujuan.

<a id="quality-alerts"></a>
### Peringatan Kualitas (Quality Alerts)
Saat ditemukan cacat barang, ketidaksesuaian pemasok, atau kerusakan kemasan:

1. Buka **Inventory → Operations → Quality Alerts** lalu klik **New**.
2. Isi judul yang jelas, pilih **Product** terdampak, **Lot/Serial** (opsional), **Quality Team**, **Priority**, serta catatan akar masalah dan tindakan perbaikan.
3. Jalankan siklus statusnya: **New** → **Confirmed** → **Mark Solved** (**Solved**) setelah tindakan korektif terverifikasi.

![Quality Alert melacak temuan cacat produk, tim QA penanggung jawab, prioritas, hingga tahap penyelesaian Solved.](../../../assets/user-manual/inventory/quality-alert.webp)

<a id="fleet-and-delivery"></a>
## Mengelola Armada Kendaraan dan Kurir Pengiriman

* **Vehicle Categories & Fleet Vehicles** (**Inventory → More → Configuration → Vehicle Categories** dan **Fleet Vehicles**): Kelola kendaraan pengiriman internal (misalnya *Delivery Van 01*), nomor polisi, pengemudi, kapasitas, dan kategori kendaraan untuk penjadwalan pengiriman.
* **Delivery Carriers & Pengaturan Pengiriman** (**Inventory → More → Configuration → Settings**): Aktifkan opsi pengiriman/kurir untuk menautkan metode pengiriman dan perhitungan ongkos kirim pada pesanan penjualan serta pengiriman keluar.
  * Masukkan tarif dan batas pengiriman dalam mata uang perusahaan. Sistem mengonversi biaya untuk pesanan dalam mata uang lain.
  * **Add Shipping** mempertahankan satu baris ongkos kirim per penawaran. Pilih **Delivery Method** lain lalu klik lagi untuk mengganti biaya lama.
  * Pengiriman pesanan terkonfirmasi dan setiap backorder memakai metode pengiriman dari pesanan tersebut.
  * Setelah pengiriman selesai, klik **Dispatch to Carrier** dan isi nomor pelacakan dari kurir. Klik lagi untuk mengoreksi nomor.

<a id="warehouse-barcodes"></a>
## Menggunakan Barcode dan Nomenklatur GS1

* Tetapkan barcode unik pada setiap produk di **Products → General Information → Barcode**.
* Atur aturan penguraian barcode (termasuk pengenal aplikasi GS1 untuk GTIN, lot, dan tanggal kedaluwarsa) di **Settings → Reference Data → Barcode rules**.
* Label karton mengenali produk baik nomor di kartu produknya terdiri dari 8, 12, 13 maupun 14 digit. Pemindaian kode kemasan seperti karton berisi 12 buah menghitung jumlah satuan di dalamnya.
* Pada penerimaan barang, pemindaian lot menyimpan tanggal kedaluwarsa yang tertera pada label.
* **Cancel** pada sesi pemindaian menghapus kuantitas yang dipindai dalam sesi tersebut dari transfer. Kuantitas dari sesi lain tetap tersimpan. Untuk sesi sebelum versi ini, periksa **Detailed Operations** setelah pembatalan karena jumlahnya tidak otomatis dihapus.
* Untuk menampilkan barcode yang dapat dipindai pada slip transfer, faktur, atau dokumen cetak lainnya, lihat [Barcode pada Laporan Cetak](report-barcodes.md).

<a id="troubleshooting"></a>
## Mengatasi Kendala Kualitas & Pengiriman

* **Pemeriksaan kualitas tidak muncul saat penerimaan**. Pastikan **Quality Control Point** aktif dan cocok dengan produk atau kategori serta **Operation Type** yang tepat pada transfer, misalnya *Receiving*. Jika transfer sudah dikonfirmasi sebelum titik kontrol dibuat, klik **Validate** sekali untuk membuat pemeriksaan.
* **Mencatat Cacat Setelah Pemeriksaan Gagal**: Bila suatu pemeriksaan ditandai **Fail**, buat **Quality Alert** terkait di **Inventory → Operations → Quality Alerts** untuk menugaskan investigasi akar masalah dan tindak lanjut korektif ke tim QA.
