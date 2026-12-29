---
schema: 1
id: user/accounting-exceptions
title: "Anomali Akuntansi"
description: "Gunakan pemeriksaan setiap jam untuk menemukan entri terposting yang mungkin salah: jumlah atau akun yang tidak biasa, dokumen pemasok yang dicatat dua kali, atau rekening bank pemasok yang berubah. Atur pemeriksaan, tinjau temuannya, dan kenali batas kemampuannya."
audience: "functional"
kind: "task"
module: "account_exceptions"
version: "next"
lang: "id"
source_hash: "e8d7800a490f640e677c88aa685fafe0121474141b46b944c139d05d67c0b518"
models: []
rpc: []
spec_ids: []
---
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Anomali Akuntansi

Setiap jam, ERPForAll membaca entri yang sudah diposting di suatu perusahaan dan menampilkan yang mungkin salah. Di layar, temuan ini disebut **Exceptions**. Anda dapat memeriksanya sebelum membayar tagihan atau menutup bulan. Sistem membandingkan setiap entri dengan riwayat perusahaan itu sendiri dan menunjukkan angka yang mendasari setiap anomali. Fitur ini tidak memerlukan penyedia AI.

**Tidak ada transaksi yang diblokir.** Pemeriksaan ini tidak pernah mengubah, menahan, atau memposting dokumen, dan posting tidak perlu menunggunya. Anda tetap dapat membayar, merekonsiliasi, dan menutup bulan selama masih ada anomali yang belum ditinjau.

<a id="before-starting"></a>
## Prasyarat

* **Addon**: Administrator memasang **Accounting Exceptions** dari Apps.
* **Tugas latar belakang**: Pemeriksaan setiap jam berjalan di latar belakang. Tanpa server yang menjalankan tugas latar belakang, tidak ada entri yang diperiksa secara otomatis. Administrator dapat melihat pengaturannya di [How Settings affects business workflows](https://github.com/IndoERP/ERPForAll/blob/main/docs/feature-settings.md#accounting-exceptions).
* **Hak akses**: Yang dapat Anda lakukan bergantung pada peran akuntansi Anda.

| Peran | Yang dapat dilakukan |
| --- | --- |
| **Accounting Administrator** | Mengatur pemeriksaan dan mengubah pengaturannya |
| **Show Full Accounting Features** | Mengambil keputusan atas anomali, menambahkan catatan, dan menggunakan **Check now** |
| **Show Accounting Features - Readonly** | Membaca anomali dan pengaturan |

Anda hanya melihat anomali dari entri yang boleh Anda baca.

<a id="types"></a>
## Yang Dicari oleh Pemeriksaan

| Jenis | Artinya | Potensi dampak |
| --- | --- | --- |
| **Unusual amount** (jumlah tidak biasa) | Harga atau jumlah suatu baris jauh dari yang biasa. Baris dengan produk dinilai dari harga per unit sebelum diskon baris. Baris lain dinilai dari jumlahnya. | Selisih antara baris itu dan jumlah yang biasa untuk kuantitas dan diskonnya |
| **Unusual account** (akun tidak biasa) | Baris diposting ke akun yang berbeda dari baris serupa, dan mitra ini belum pernah memakai akun tersebut. | Jumlah yang diposting ke akun itu |
| **Possible duplicate** (kemungkinan duplikat) | Tagihan pemasok, struk pembelian, atau nota kredit pemasok memiliki pemasok, mata uang, dan total yang sama dengan dokumen yang dicatat sebelumnya. Selisih tanggal keduanya paling lama 31 hari. | Total dokumen yang dicatat belakangan |
| **Vendor bank account changed** (rekening bank pemasok berubah) | Ada tagihan pemasok atau struk pembelian terposting yang belum lunas, sedangkan nomor, nama pemilik, atau mitra salah satu rekening bank pemasoknya berubah. Ini juga berlaku untuk rekening milik kontak yang dipindahkan ke bawah pemasok itu dan rekening yang baru ditambahkan bagi pemasok yang sudah pernah mengirim tagihan. | Sisa yang harus dibayar pada tagihan |

**Potential Impact** ditampilkan dalam mata uang perusahaan. Artinya berbeda untuk setiap jenis, jadi jumlahkan hanya dalam satu jenis yang sama. Satu kesalahan juga dapat muncul pada dua jenis.

**Confidence** (**High**, **Medium**, atau **Low**) menunjukkan seberapa yakin sistem bahwa ada yang salah, bukan seberapa besar jumlahnya.

<a id="what-is-usual"></a>
### Cara Sistem Mengetahui yang Biasa

Jumlah dan akun dibandingkan dengan baris terposting di perusahaan yang sama selama 400 hari terakhir. Sistem memerlukan sedikitnya delapan baris yang sebanding. Penjualan dan pembelian dipisahkan, dan suatu entri tidak pernah dibandingkan dengan dirinya sendiri. Untuk jumlah yang tidak biasa, **Compared With** menunjukkan baris yang dipakai sebagai pembanding:

* **Partner and product**: baris dengan mitra, produk, dan akun yang sama. Jika kurang dari delapan, sistem memakai **Product**, yaitu produk dan akun yang sama untuk semua mitra. Kuantitas dalam satuan berbeda dikonversi terlebih dahulu.
* **Partner**: baris tanpa produk dan entri jurnal dengan mitra, pada akun yang sama.
* **Journal and account**: entri jurnal tanpa mitra, pada sisi akun yang sama (debit atau kredit).

Akun yang tidak biasa dinilai dari baris dengan produk yang sama. Baris tanpa produk dinilai dari baris mitra yang sama. Untuk entri jurnal, jurnalnya juga harus sama.

Nilai yang sudah beberapa kali muncul, misalnya harga dari daftar harga kedua, tidak dilaporkan. Entri yang masih menunggu tinjauan, sudah ditandai sebagai dikoreksi, atau sudah ditarik seluruhnya tidak dipakai sebagai contoh yang biasa. Akrual yang dibalik pada bulan berikutnya tetap dipakai.

Biaya rutin dari pemasok bukan duplikat. Jika pemasok sudah memiliki dua dokumen dengan total yang sama dalam enam bulan terakhir, dokumen berikutnya hanya dilaporkan bila datang jauh lebih cepat daripada jarak biasanya. Karena itu, dokumen kedua dari biaya bulanan yang baru akan dilaporkan satu kali.

<a id="set-up"></a>
## Mengatur Pemeriksaan

1. Buka **Accounting → More → Configuration → Exception Detection** lalu klik **New**. Setiap perusahaan memiliki satu catatan pengaturan.
2. Isi pengaturannya:

   | Pengaturan | Arti |
   | --- | --- |
   | **Check entries** | Mengaktifkan atau menonaktifkan pemeriksaan setiap jam untuk perusahaan ini. |
   | **Check entries from** | Entri dengan tanggal akuntansi yang lebih awal tidak diperiksa. Sistem mengusulkan dua minggu yang lalu. Anda dapat memilih tanggal hingga 92 hari ke belakang, tetapi tidak sebelum tanggal kunci permanen perusahaan. |
   | **Findings** | Seberapa jauh jumlah atau akun harus menyimpang dari yang biasa. Mulailah dengan **Fewer** (lebih sedikit temuan), lalu pilih **Standard** atau **More** setelah daftarnya terkendali. |
   | **Ignore below** | Anomali dengan potensi dampak di bawah nilai ini tidak dilaporkan. Dengan nilai 0, semua anomali dilaporkan. |
   | **Unusual amount**, **Unusual account**, **Possible duplicate**, **Vendor bank account changed** | Hapus centang pada jenis yang tidak perlu diperiksa. |
   | **Journals not checked** | Entri di jurnal ini dilewati, misalnya saldo awal. |

3. Klik **Save**. Pemeriksaan berikutnya mulai dari entri paling lama dalam rentang tersebut.
4. Untuk langsung memulai, klik **Check now**. Sistem memeriksa hingga 300 entri dan menyebutkan berapa yang masih menunggu. Sisanya dilanjutkan oleh pemeriksaan setiap jam.

Entri dibaca oleh pemeriksaan pertama yang berjalan sedikitnya 15 menit setelah entri diposting. **Last checked** menunjukkan waktu pemeriksaan terakhir.

| Findings | Jumlah dilaporkan mulai dari | Akun dilaporkan bila akun yang biasa mencakup sedikitnya |
| --- | --- | --- |
| **Fewer** | 2 kali dari biasanya, atau separuhnya | 97% baris serupa |
| **Standard** | 1,5 kali dari biasanya, atau dua pertiganya | 90% baris serupa |
| **More** | 1,35 kali dari biasanya, atau tiga perempatnya | 80% baris serupa |

Batas bawah hanya berlaku untuk harga produk. Jumlah itu juga harus jelas berada di luar rentang jumlah sebelumnya yang wajar. Dengan **Fewer** dan **Standard**, akun dilaporkan hanya jika belum pernah dipakai oleh baris serupa. **More** juga melaporkan akun yang jarang dipakai. **Findings** tidak memengaruhi duplikat dan rekening bank.

Perubahan pengaturan berlaku untuk entri yang diperiksa setelahnya. Agar entri dibaca lagi dari awal, pilih tanggal yang lebih awal di **Check entries from**. Anda juga dapat menonaktifkan **Check entries**, menyimpan, lalu mengaktifkannya lagi. Keputusan yang sudah Anda ambil tetap berlaku.

<a id="review"></a>
## Meninjau Anomali

1. Buka **Accounting → More → Exceptions → To Review**. Anomali dengan keyakinan tertinggi muncul paling atas, dan **Why** menjelaskan alasannya secara singkat. Penghitung di atas daftar menunjukkan anomali dengan keyakinan tinggi, kemungkinan duplikat, dan rekening bank yang berubah.
2. Buka satu anomali lalu baca ringkasan dan buktinya. **Open document** membuka faktur, tagihan, atau entri jurnal. **Open other document** membuka dokumen sebelumnya dari kemungkinan duplikat. **Similar entries** menampilkan baris jurnal yang dipakai sebagai pembanding, beserta baris serupa yang tidak ikut dihitung, misalnya dari tagihan yang sudah dikreditkan seluruhnya.
3. Ambil keputusan dengan salah satu tombol:

   | Tombol | Kapan dipakai | Yang terjadi |
   | --- | --- | --- |
   | **Mark as corrected** | Dokumennya salah. Koreksi dahulu dengan cara biasa: kembalikan ke draf jika perusahaan mengizinkan, balik entrinya, atau terbitkan nota kredit. | Mencatat keputusan Anda dan catatan opsional. Tombol ini tidak mengubah dokumen. |
   | **No action needed** | Dokumennya benar. | Meminta alasan dan mencatat jawaban Anda. Sistem [belajar dari keputusan ini](#what-it-learns). |
   | **Add note** | Anda punya pertanyaan atau temuan sendiri. | Menyimpan catatan. Status anomali tidak berubah. |
   | **Reopen** | Keputusan sebelumnya keliru. | Mengembalikan anomali ke daftar dan membatalkan pelajaran yang diambil sistem darinya. |

Untuk memutuskan beberapa anomali sekaligus, pilih anomali di daftar lalu klik **Actions → Mark as corrected** atau **Actions → No action needed**. Kedua tindakan ini tidak meminta catatan. Tab **History** menyimpan setiap langkah beserta tanggal, pengguna, dan catatannya.

Sebelum menutup bulan, kelompokkan **To Review** menurut **Company** atau **Period** untuk melihat yang masih terbuka.

<a id="closed-automatically"></a>
### Anomali yang Ditutup Sistem

Status anomali menjadi **Closed automatically** jika tidak ada lagi yang perlu ditinjau:

* Dokumen dikembalikan ke draf atau dibatalkan. Ini juga berlaku bila dokumen dikoreksi, diposting lagi, dan sudah tidak menyimpang.
* Faktur atau tagihan dikreditkan seluruhnya, atau entri jurnal dibalik seluruhnya pada bulan yang sama. Jika akrual dibalik pada bulan berikutnya, anomalinya tetap terbuka karena bulan pertama masih salah. Anomali rekening bank ditutup hanya selama nota kreditnya masih dicocokkan dengan tagihan. Jika pencocokan itu dilepas, tagihan dapat dibayar lagi dan dilaporkan lagi.
* Dokumen lain dari kemungkinan duplikat sudah ditarik.
* Nomor, nama pemilik, dan mitra rekening bank kembali seperti yang sudah diverifikasi, dan mitra itu berada di bawah perusahaan yang sama seperti sebelumnya.

**Accounting → More → Exceptions → All Exceptions** menampilkan anomali tersebut beserta yang sudah Anda putuskan. Gunakan filter **To review**, **Corrected**, **No action needed**, **Closed automatically**, dan **With note**.

<a id="on-the-document"></a>
### Pada Dokumen dan Ringkasan

Faktur, tagihan, atau entri jurnal terposting menampilkan pemberitahuan di atas judulnya selama ada anomali yang belum ditinjau. Contohnya:

> 1 exception to review. Line "Cleaning" is $ 1,300.00: 13 times the usual $ 100.00 for this vendor (16 entries). The entry is not blocked.

Pada contoh ini, baris "Cleaning" bernilai 13 kali dari biasanya untuk pemasok tersebut, dibandingkan dengan 16 entri. Jika ada beberapa anomali, pemberitahuan menjelaskan yang keyakinannya tertinggi. **View details** membuka daftarnya. Tombol **Exceptions** di bagian atas formulir menghitung semua anomali dokumen itu, termasuk yang sudah diputuskan atau ditutup.

**Accounting → More → Exceptions → Overview** menampilkan satu kartu per perusahaan dengan banyaknya anomali dan potensi dampak setiap jenis. Kartu itu juga menunjukkan kapan perusahaan terakhir diperiksa dan, jika pemeriksaan terakhir gagal, apa penyebabnya, sehingga daftar yang kosong tidak disangka hasil yang baik. Klik angkanya untuk membuka daftar. Klik kartunya untuk melihat pengaturan dan **Last checked**.

Jika aplikasi ERX terpasang, **My work** menampilkan kelompok **Exceptions to review** (Anomali yang perlu ditinjau). Angkanya menghitung anomali, dan satu dokumen bisa memiliki beberapa anomali.

<a id="confirm-bank-account"></a>
### Mengonfirmasi Rekening Bank yang Berubah

1. Hubungi pemasok melalui kontak yang sudah Anda kenal. Jangan memakai nomor telepon atau alamat dari pesan yang memberitahukan perubahan itu.
2. Bandingkan nomor yang diberikan pemasok dengan **New Account Number** dan **Previous Account Number** pada anomali. Nomor sebelumnya kosong jika rekening baru ditambahkan atau berubah sebelum pertama kali dibaca sistem.
3. Jika rekeningnya benar, klik **No action needed** dan tuliskan cara Anda mengonfirmasinya. Rekening itu kini terverifikasi untuk perusahaan tersebut dan anomali lain dari perubahan yang sama ikut selesai. Keputusan ini tidak bisa dibuka kembali. Perubahan berikutnya menimbulkan anomali baru.
4. Jika rekeningnya salah, jangan membayar ke sana. Pulihkan data sebelumnya, maka anomalinya ditutup otomatis. Koreksi lain pada rekening itu dianggap perubahan baru yang juga harus dikonfirmasi. Rekening yang baru ditambahkan tidak memiliki data sebelumnya, jadi perbaiki lalu minta konfirmasi. **Mark as corrected** ditolak selama data barunya menunggu konfirmasi, karena data itu masih tercatat pada rekening.

Siapa pun yang menulis pada rekening bank selama perubahannya menunggu tidak bisa mengonfirmasinya, begitu pula pengguna yang memindahkan kontaknya ke bawah perusahaan lain. Akuntan lain harus melakukannya. Ringkasannya menyebutkan pengguna yang membuat perubahan terakhir.

Perubahan dilaporkan pada setiap tagihan dan struk pembelian terposting dari pemasok itu yang belum lunas, karena saat mencatat pembayaran Anda dapat memilih rekening mana pun milik pemasok. Ringkasannya menyebutkan apakah dokumen itu mencantumkan rekening yang berubah. Keyakinannya lebih rendah jika dokumen mencantumkan rekening aktif lain. Karena itu, memilih **Recipient Bank** lain pada tagihan tidak menutup anomalinya. Selama belum dikonfirmasi, setiap tagihan lain dari pemasok ini juga dilaporkan.

<a id="what-it-learns"></a>
## Yang Dipelajari Sistem dari "No Action Needed"

| Jenis | Yang tidak lagi dilaporkan |
| --- | --- |
| **Unusual amount** | Nilai dalam rentang 10% dari yang Anda terima. Dengan produk: produk dan akun yang sama, untuk semua mitra. Tanpa produk: mitra dan akun yang sama. Pada entri jurnal: jurnal, akun, dan sisi yang sama. |
| **Unusual account** | Akun ini untuk mitra yang sama, apa pun produknya. |
| **Possible duplicate** | Pasangan dokumen ini. Keduanya dihitung sebagai dua biaya yang memang terjadi, sehingga dokumen berikutnya dengan jarak hari yang sama dianggap biaya rutin. |
| **Vendor bank account changed** | Rekening ini dengan nomor, nama pemilik, dan mitranya saat ini, selama mitra itu berada di bawah perusahaan yang sama. |

Yang Anda terima untuk penjualan tidak berlaku untuk pembelian. Sistem hanya belajar dari anomali yang berstatus **No action needed** saat pemeriksaan berjalan, jadi **Reopen** membatalkan pelajaran tersebut.

Pilih **No action needed** hanya jika Anda tahu bahwa dokumennya benar. Jika tidak, kesalahan yang sama tidak akan dilaporkan lagi. Bila ragu, tambahkan catatan dan biarkan anomalinya terbuka.

<a id="not-detected"></a>
## Yang Tidak Ditemukan oleh Pemeriksaan

Daftar yang kosong tidak membuktikan bahwa pembukuan sudah benar. Kasus berikut tidak dilaporkan:

* **Transaksi yang jarang terjadi**: Jumlah atau akun dengan kurang dari delapan baris sebanding dalam 400 hari, misalnya biaya triwulanan atau produk baru.
* **Kuantitas atau diskon yang salah**: 100 unit alih-alih 10 dengan harga yang benar, atau persentase diskon yang keliru.
* **Jumlah terlalu kecil tanpa produk**: Hanya harga produk yang dilaporkan bila terlalu rendah. Baris lain dilaporkan bila terlalu tinggi.
* **Kesalahan yang sudah menjadi kebiasaan**: Harga keliru yang sudah beberapa kali muncul atau akun keliru yang pernah dipakai baris serupa, misalnya sebelum Anda mengatur pemeriksaan ini. Jika harga keliru yang sama diposting pada banyak dokumen, hanya beberapa yang pertama dilaporkan. **Similar entries** juga menampilkan yang lain.
* **Entri lama**: Entri bertanggal sebelum **Check entries from** atau lebih dari 92 hari yang lalu tidak diperiksa, walaupun baru diposting hari ini.
* **Jurnal lain**: Entri di **Journals not checked** dan entri jurnal di luar jurnal berjenis **Miscellaneous**. Pembayaran, entri bank, dan entri penutup tidak diperiksa.
* **Koreksi dan pajak**: Pembalikan penuh, entri yang sudah ditarik seluruhnya, nota kredit yang hanya mengoreksi harga, baris retur pada faktur, dan baris pajak tidak dibandingkan.
* **Akun pada entri jurnal tanpa mitra**: Jumlahnya diperiksa, akunnya tidak.
* **Sebagian duplikat**: Dokumen pelanggan tidak diperiksa duplikatnya. Dokumen pemasok dengan pemasok, mata uang, atau total berbeda, atau berselisih tanggal lebih dari 31 hari, tidak dikenali. Begitu pula salinan kedua yang datang pada saat biaya berikutnya memang diharapkan.
* **Sebagian rekening bank**: Rekening pertama pemasok baru yang ditambahkan sebelum tagihan pertamanya dianggap sudah dikenal. Begitu juga rekening yang terakhir diubah sebelum **Check entries from**, atau yang kontaknya sudah dipindahkan ke bawah pemasok sebelum rekening itu pertama kali dibaca sistem. Jangan mengandalkan tagihan berstatus draf sebagai tagihan lama: jika tagihan pemasok dikembalikan ke draf, rekening pertama yang ditambahkan bagi pemasok itu dapat dianggap sudah dikenal, meskipun tagihannya diposting lagi dengan rekening itu. Semua rekening bank dipantau, termasuk milik perusahaan Anda sendiri dan karyawannya, tetapi perubahannya hanya tampak pada tagihan pemasok dan struk pembelian terposting yang belum lunas dan yang mencantumkan rekening itu atau berasal dari mitra pemiliknya. Perubahan pada rekening penerima pembayaran pelanggan tidak dilaporkan sampai ada dokumen seperti itu.
* **Tagihan yang kontaknya pindah ke perusahaan lain**: Jika kontak pada tagihan yang belum lunas dipindahkan ke bawah perusahaan lain, sejak itu tagihannya menjadi milik perusahaan tersebut dan dapat dibayar ke rekening perusahaan itu yang sudah diverifikasi. Pemeriksaan memantau rekening bank dan pemiliknya, bukan kontak pada tagihan.
* **Yang terjadi di antara dua pemeriksaan**: Rekening bank dibaca satu kali setiap jam. Tagihan yang dibayar sebelum pemeriksaan berikutnya tidak dilaporkan, begitu pula perubahan yang dibatalkan sebelumnya. Jika dua orang menulis pada rekening bank yang sama atau kontaknya dalam jam itu, sistem hanya mengenal yang terakhir dan tidak mencegah yang lain mengonfirmasi perubahannya.
* **Pembayaran**: Pemeriksaan memperingatkan Anda sebelum tagihan dibayar. Pembayarannya sendiri tidak diperiksa saat dicatat. Nota kredit pelanggan yang dananya dikembalikan ke rekening bank pelanggan tidak dipantau.
* **Dokumen lain**: Draf, pesanan, dan transfer stok tidak diperiksa.

<a id="troubleshooting"></a>
## Mengatasi Kendala

* **Last checked kosong atau sudah lama**: Klik **Check now**. Jika berhasil tetapi **Last checked** tidak berubah sendiri setiap jam, server tidak menjalankan tugas latar belakang untuk pemeriksaan ini. Hubungi administrator.
* **Last error muncul di pengaturan**: Pemeriksaan terakhir untuk perusahaan ini gagal. Sistem mencoba lagi pada pemeriksaan berikutnya. Jika pesannya tetap ada, sampaikan kepada administrator.
* **"A check is running, try again in a minute."**: Pemeriksaan setiap jam sedang membaca perusahaan ini. Coba lagi sebentar lagi.
* **Check now menyebutkan entri yang masih menunggu**: Sistem membaca hingga 300 entri sekaligus. Entri yang diposting dalam 15 menit terakhir juga masih menunggu.
* **Pemeriksaan pertama menemukan terlalu banyak**: Pilih **Fewer**, naikkan **Ignore below**, atau tambahkan jurnal berisi entri otomatis ke **Journals not checked**. Setelah itu, nonaktifkan **Check entries**, simpan, lalu aktifkan lagi. Pemeriksaan berikutnya membaca ulang entri dan menutup anomali yang tidak lagi dilaporkan menurut pengaturan baru, kecuali anomali rekening bank. Dari sisanya, pilih yang memang benar lalu klik **Actions → No action needed**.
* **"You changed this bank account or its contact yourself."**: Anda melakukannya selama perubahan itu menunggu, meskipun kemudian ada orang lain yang menulis pada rekening itu. Minta akuntan lain mengonfirmasinya kepada pemasok.
* **"This bank account still has values that nobody verified."**: Anomali seperti ini tidak dapat ditandai sebagai dikoreksi. Pulihkan data sebelumnya, atau minta akuntan lain [mengonfirmasi data barunya](#confirm-bank-account).
