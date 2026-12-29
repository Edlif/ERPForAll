---
schema: 1
id: user/configure-your-workspace
title: "Mengatur Ruang Kerja, Discuss, Email Keluar, dan Asisten AI"
description: "Mengatur konfigurasi modul, mengelola pengguna, kata sandi, SSO, dan perusahaan, berkolaborasi lewat Discuss, Aktivitas Chatter, dan email keluar, serta memakai Asisten AI secara aman."
audience: "functional"
kind: "task"
module: "base"
version: "next"
lang: "id"
source_hash: "531310daafe5900a228677f5182060a5f1728a01ac2d389c48bb265c5c87df41"
models: []
rpc: []
spec_ids: []
---
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Mengatur Ruang Kerja, Discuss, Email Keluar, dan Asisten AI

Gunakan pemilih perusahaan untuk menentukan data perusahaan mana yang Anda lihat dan ubah. Buka **Settings** untuk mengatur opsi global maupun per perusahaan, mengelola pengguna, kata sandi, SSO, dan hak akses, berkolaborasi bersama tim melalui **Discuss**, **Chatter**, **Aktivitas**, dan **Email Keluar**, serta menggunakan **AI Assistant** bawaan.

<a id="before-starting"></a>
## Prasyarat dan Peran Akses

Sebelum mengubah konfigurasi atau mengelola pengguna, pastikan peran akses Anda memadai:

* **Settings Administration**: Diperlukan untuk mengubah pengaturan global dan per perusahaan, mengelola pengguna, perusahaan, grup akses, nomor urut (sequence), dan parameter teknis.
* **Internal User**: Dapat melihat dokumen pada perusahaan yang diberikan, berpindah perusahaan aktif, mengatur preferensi pribadi (**My preferences**), menulis catatan di chatter, dan memakai Asisten AI bila penyedia AI sudah dikonfigurasi.
* **Penugasan Perusahaan Aktif**: Setiap pengguna harus terhubung minimal ke satu perusahaan aktif untuk membuat dokumen yang bergantung pada perusahaan.

<a id="find-module-settings"></a>
## Menemukan dan Mengubah Pengaturan Modul

Anda dapat membuka pengaturan dari aplikasi **Settings** atau langsung lewat **Configuration → Settings** di dalam Akuntansi, Pembelian, Penjualan, atau Inventaris:

1. Buka **Settings** dari pemilih aplikasi.
2. Pada bilah kiri, pilih aplikasi yang ingin dikonfigurasi (`Settings`, `Accounting`, `Purchase`, `Sales`, `Inventory`, `Reporting`, `Notes`, `Web`, serta tema yang terpasang).
3. Gunakan kolom **Search settings** di bagian atas untuk mencari opsi konfigurasi; hapus kata pencarian atau tekan **Escape** untuk menampilkan kembali semua blok.
4. Pilih cakupan pengaturan:
   * **Current company**: Perubahan hanya berlaku untuk perusahaan yang aktif di pojok kanan atas.
   * **Global settings**: Perubahan berlaku untuk seluruh database.
5. Aktifkan kotak centang atau ubah nilainya, lalu klik **Save** (`Alt+S`). Klik **Discard** (`Alt+J`) untuk membatalkan perubahan yang belum disimpan.

![General Settings memungkinkan administrator mengatur opsi per perusahaan maupun global untuk setiap aplikasi.](../../../assets/user-manual/getting-started/general-settings.webp)

<a id="manage-users-and-companies"></a>
## Mengelola Pengguna, Hak Akses, dan Perusahaan

Dari menu atas **Settings**, buka **Users & Companies**:

1. **Users** (**Settings → Users & Companies → Users**): Membuat akun pengguna internal, menetapkan perusahaan yang diizinkan, perusahaan bawaan, serta peran akses per aplikasi (misalnya Accounting Read-Only vs Accountant, Purchase User vs Administrator, HR User vs Officer). Setiap pengguna baru tanpa **Contact** juga mendapat kontak dengan nama dan alamat emailnya, yang tampil sebagai penulis pesannya. **Time Zone** menentukan zona waktu untuk membaca dan memasukkan tanggal serta waktu. Pengguna baru mengikuti zona perusahaan bawaan. Daftar pengguna menampilkan zona masing-masing. Jika kosong, sistem memakai UTC. Atur zona yang sesuai. Jika zona waktu perangkat memiliki selisih UTC yang berbeda dari zona pengguna, muncul pemberitahuan dengan pilihan **Pakai** untuk menyimpan zona perangkat pada pengguna atau **Tetap pakai** untuk mempertahankan zona saat ini. Pengguna portal perlu meminta administrator. Waktu yang sudah tersimpan tetap menunjuk saat yang sama dan tampil dalam zona baru.
2. **Companies** (**Settings → Users & Companies → Companies**): Mengelola nama hukum, mata uang utama, alamat, NPWP/Tax ID, logo, dan hierarki induk/anak untuk struktur multi-perusahaan. Perubahan nama perusahaan juga memperbarui nama kontak yang tercetak pada alamat dokumen. Periksa mata uang sebelum transaksi pertama. Setelah perusahaan atau cabangnya memiliki entri jurnal, termasuk draf, mata uang tidak bisa diubah. Buat perusahaan baru untuk pembukuan dalam mata uang lain.
   Halaman **Document Layout** pada formulir perusahaan mengatur tampilan dokumen cetak, seperti penawaran, pesanan penjualan, faktur, dan pesanan pembelian, termasuk PDF yang dilampirkan pada email. Hanya administrator yang bisa mengubahnya, dan setiap perusahaan memiliki nilai sendiri. Kolom yang kosong memakai tampilan standar.
   * **Layout Style**: **Shaded title** memberi latar abu-abu muda pada judul dokumen. **Bordered tables** memberi garis di sekeliling setiap sel pada tabel baris dan total.
   * **Font**: **Serif** mencetak dokumen dengan Noto Serif. Kosongkan untuk memakai huruf standar, Noto Sans.
   * **Header Text**: Satu baris, paling banyak 100 karakter, di bawah nama dan alamat perusahaan pada setiap halaman, misalnya slogan atau nomor izin.
   * **Brand Colour**: Warna judul dokumen dan total. Pilih warna gelap karena keduanya dicetak di atas latar terang.
3. **Groups** (**Settings → Users & Companies → Groups**): Meninjau grup fitur seperti Pelacakan Lot & Nomor Seri, Budgeting & AVC, atau Konsolidasi Grup.
4. **Preferensi Pribadi, Konfirmasi Identitas & Ubah Kata Sandi**:
   * Klik nama profil Anda di pojok kanan atas lalu pilih **My preferences** untuk mengganti bahasa antarmuka, tema terang/gelap/sistem, preferensi notifikasi, zona waktu (di halaman **Calendar**), atau kata sandi.
   * Untuk integrasi, buka **Account Security → Kelola kunci API JSON-2 → Kunci API baru**. Isi nama integrasi dan kata sandi saat ini, lalu pilih **Buat kunci API**. Kunci mengikuti hak akses Anda. Salin ke tempat aman sebelum menutup panel. **Detail koneksi** menampilkan cara memakainya. Untuk menghentikan akses, cari nama kuncinya dan pilih **Cabut → Cabut kunci**.
   * Untuk menghubungkan klien AI, buka **Account Security → Manage MCP connections → New MCP connection**. Koneksi **Read only** memerlukan nama dan kata sandi ERP Anda. Koneksi **Read and write** dibuat dalam dua langkah:
     1. **Review access**: isi nama, lalu tulis model dan metode yang boleh dipakai klien. Tombol **Read only**, **Read, create and write**, dan **All standard methods** mengisi daftar metode, dan daftarnya tetap dapat Anda ubah. Hasil tinjauan menampilkan setiap operasi; hapus yang bertanda **Unavailable**.
     2. **Create connection**: periksa daftar yang sudah ditinjau, masukkan kata sandi ERP Anda, lalu salin token yang hanya ditampilkan sekali.
   * Jika ada isian yang kurang atau ditolak, pesannya muncul di bawah tombol formulir dan kolom yang perlu diperbaiki diberi tanda.
   * Tindakan keamanan sensitif menampilkan dialog **Confirm identity** khusus lengkap dengan tombol tampilkan/sembunyikan kata sandi.
   * Untuk mereset kata sandi hingga 100 akun, administrator membuka **Settings → Users & Companies → Users**, memilih penggunanya, lalu memilih **Actions → Reset passwords**. Dialognya menampilkan setiap akun terpilih pada kotak terpisah berlabel; mengosongkan kolom kata sandi akun tertentu membiarkan kata sandinya tidak berubah.
   * **Generate passwords** di dialog itu memberi setiap pengguna terpilih kata sandi acak yang berbeda dan mudah dibacakan. Mengetik kata sandi sendiri tetap bisa, dan kata sandi yang sudah dibuat dapat disunting sebelum disimpan.
   * **Copy list** dan **Download list** memberi satu baris per pengguna (login dan kata sandi) untuk pengelola kata sandi Anda. Kata sandi yang dibuat hanya tampil di dialog ini: ambil daftarnya sebelum menekan **Reset passwords**, dan hapus berkas unduhan setelah diimpor. Di dalam daftar, login yang diawali `=`, `+`, `-` atau `@` diberi tanda petik tunggal di depan agar tidak dijalankan sebagai rumus oleh aplikasi lembar kerja.
   * ERPForAll tidak memaksa penggantian kata sandi saat pertama kali masuk. Minta setiap orang mengganti kata sandinya lewat **My preferences**.
5. **Penyedia Identitas SSO & Koneksi MCP**: Administrator pengaturan dapat mengonfigurasi penyedia single sign-on **OpenID Connect (OIDC)** (lengkap dengan diagnostik bawaan), mengaudit sesi pengguna aktif, dan meninjau **MCP Connections** terdelegasi di **Settings → Technical**.

![Daftar Users menampilkan seluruh akun aktif, identitas login, dan cakupan perusahaan masing-masing.](../../../assets/user-manual/getting-started/users-list.webp)

<a id="give-a-customer-portal-access"></a>
### Memberi pelanggan akses portal

Akun portal melihat dokumen milik satu kontak, misalnya penawaran yang dikirim kepadanya untuk ditandatangani secara online dan tiket dukungannya. Hubungkan akun ke kontak pelanggan yang sudah ada. Dengan kontak baru, pelanggan tidak menemukan satu pun dokumen itu.

1. Buka pelanggan di **Contacts** dan periksa **Email**-nya. Kabar tiket dikirim ke alamat itu, dan pembuatan akun tidak mengisinya pada kontak yang sudah ada.
2. Buka **Settings → Users & Companies → Users**, lalu buat pengguna dengan nama pelanggan dan sebuah login. Login yang berupa alamat email diusulkan sebagai alamat email akun.
3. Pada **Contact**, pilih kontak yang tercantum di penawaran dan tiket. Pada pengguna baru, isian yang kosong membuat kontak baru. Jangan mengosongkannya pada akun yang sudah ada: akun itu menjadi tanpa kontak dan tidak dapat mengirim pesan atau tiket sampai Anda memilih kontak lagi.
4. Di bagian **Access Rights**, pilih perusahaannya. Pada **Groups**, hapus centang **Internal User** dan grup lain yang terpilih, lalu centang **Portal**. Simpan.
5. Atur kata sandi lewat **Change password** dan sampaikan secara pribadi bersama alamat ERP Anda.

Beberapa akun boleh memakai kontak yang sama dan akan melihat dokumen yang sama. Jika Anda memilih kontak lain pada sebuah akun, akun itu beralih melihat dokumen kontak tersebut. Selama nama atau alamat email akun sama dengan milik kontaknya, mengubahnya pada akun juga mengubah kontak itu.

Untuk banyak akun:

1. Impor kontak beserta alamat emailnya, seperti dijelaskan di [Impor Data Terpandu](data-import-and-export.md#guided-import).
2. Di daftar **Users**, impor akunnya dengan kolom `name`, `login`, `email`, `partner_id` (kontak), `company_id`, `company_ids`, dan `group_ids` (`Portal`). Jika ada beberapa kontak bernama sama, pakai `partner_id/id` berisi External ID kontaknya.
3. Pilih hingga 100 pengguna baru, pilih **Actions → Reset passwords**, lalu gunakan **Generate passwords**. Ambil daftarnya dan sampaikan setiap kata sandi secara pribadi. Ulangi untuk pengguna berikutnya.

Jika semua akun memakai satu domain email, operator server dapat mengaktifkan pembuatan akun otomatis pada single sign-on sebagai gantinya. Orang dengan alamat terverifikasi di domain itu mendapat akun portal di satu perusahaan saat pertama kali masuk. Akun tersebut memakai kontak baru, jadi pilih kontak pelanggannya setelah itu.

ERPForAll tidak mengirim email undangan dan tidak menyediakan pemulihan kata sandi mandiri. Pelanggan yang lupa kata sandi meminta yang baru kepada Anda. Dengan single sign-on, kata sandi ditangani penyedia identitas.

<a id="switch-active-company"></a>
## Berpindah Perusahaan dan Menjaga Suntingan

Pada database multi-perusahaan, ganti atau gabungkan konteks perusahaan dari pojok kanan atas:

1. Klik nama perusahaan aktif pada bilah atas kanan.
2. Klik langsung nama perusahaan untuk berpindah ke satu perusahaan, atau centang beberapa perusahaan sekaligus untuk melihat data lintas anak perusahaan.
3. Klik **Confirm** untuk memuat ulang ruang kerja sesuai cakupan perusahaan yang dipilih.
4. **Pelindung Perubahan Belum Disimpan**: Jika ada suntingan yang belum disimpan di form, sistem menampilkan dialog untuk **Remain** (tetap mengedit) atau **Discard** (batalkan suntingan lalu pindah perusahaan).

Satu dokumen selalu milik satu perusahaan, juga saat Anda melihat beberapa perusahaan sekaligus. Isian pada dokumen hanya menawarkan data yang dapat dipakai perusahaan itu: miliknya sendiri, milik perusahaan induk yang dibagikan, dan data tanpa perusahaan. Misalnya, isian **Account** pada baris tagihan tidak menampilkan akun perusahaan lain. Isian yang menentukan perusahaan, seperti proyek pada tugas, menampilkan data semua perusahaan yang sedang Anda lihat, dan dokumen mengikuti pilihan itu. Untuk memakai data perusahaan lain, pindah dulu ke perusahaan itu sebelum membuat dokumen.

<a id="building-my-dashboard"></a>
## Menyusun Dasbor Saya

Setiap pengguna internal memiliki **Dasbor Saya** yang bersifat pribadi untuk setiap perusahaan aktif. Tata letak mengikuti perusahaan pertama di daftar pilihan. Pilihan perusahaan menentukan dokumen yang dapat Anda lihat. Kartu yang tersimpan bisa dibuka dari perangkat lain.

1. Buka tampilan dari menu, atur pencarian, kelompok, kolom atau ukuran pivot, lalu pilih **Tambahkan ke Dasbor Saya**. Periksa judul dan pilih **Tambah**. Jika formulir masih baru, simpan dokumen terlebih dahulu.
2. Buka **Dasbor Saya**. Pilih **Simpan tampilan** untuk mengingat perubahan berikutnya. Pilih **Buka sumber** untuk kembali ke layar asal yang tersimpan. Kartu membaca ulang dokumen sesuai hak akses Anda saat ini.
3. Pilih **Ubah tata letak**. Seret pegangan **Pindahkan kartu** ke kartu tujuan untuk mengubah urutan. Seret sudut bawah kartu untuk mengubah ukuran mengikuti kisi. Tekan Esc untuk membatalkan gerakan. Kedua pegangan juga mendukung tombol panah. Anda tetap bisa memakai tombol pemindahan dan ukuran. Pilih **Simpan tata letak** untuk menyimpan perubahan atau **Batal** untuk mengembalikan susunan sebelumnya. Pada layar sempit, kartu tersusun dalam satu kolom sesuai urutan baca.
4. Untuk melepas kartu, selesaikan suntingan pada kartu tersebut, pilih **Hapus** saat mengatur tata letak lalu simpan. Dokumen asal tetap ada di ERP.

Anda bisa menyematkan tampilan daftar, formulir, Kanban, pivot, grafik, kalender, Gantt, hierarki, aktivitas, peta dan kisi dari aksi jendela tersimpan. Laporan interaktif dan analisis dimensi juga bisa menyimpan pilihannya sendiri. Hasil aksi sementara, dialog, unduhan dan aksi klien yang belum mendukung dasbor tidak dapat disematkan.

<a id="trying-dashboard-filters"></a>
### Mencoba filter dan menyunting beberapa dokumen

Pilih **Tambah filter** untuk mencoba periode atau nilai yang sama persis dengan isi kolom. Untuk relasi, masukkan ID dokumen. Rentang tanggal mengikuti zona waktu Anda dan mencakup hari terakhir. Periode berlaku otomatis jika hanya ada satu kolom tanggal yang sesuai. Jika ada tanggal pesanan dan tanggal faktur, pilih salah satunya melalui **Pengaturan**. Filter lain dicocokkan berdasarkan nama, jenis kolom dan model relasi.

Secara bawaan, **Ganti sementara** menggantikan syarat pencarian tersimpan pada kolom yang sama. Lepas filter untuk memulihkan syarat semula. **Gabungkan** mengharuskan kedua syarat terpenuhi. **Abaikan** mengecualikan kartu tersebut. Kondisi campuran seperti tanggal pesanan **atau** cabang tetap utuh dan kartu menampilkan peringatan bila penggantian meragukan. Batasan aksi dan aturan akses selalu berlaku. Pemetaan kolom tersimpan bersama kartu. Filter sementara tetap ada saat Anda membuka dokumen sumber di tab yang sama dan terhapus saat halaman dimuat ulang. Laporan bertanda **Periode · tidak berlaku** memakai tanggal laporannya sendiri.

Anda dapat menyunting dua kartu secara terpisah. **Menunggu pemuatan ulang** berarti kartu akan diperbarui setelah Anda menyimpan atau membuang drafnya. Saat menyimpan formulir, ERP memeriksa nilai yang dibaca saat Anda mulai menyunting. Jika orang lain mengubahnya, tinjau draf sebelum memuat ulang. Perubahan tata letak di tab lain memiliki peringatan konflik tersendiri. Draf hanya berada di tab peramban saat ini dan hilang jika tab ditutup paksa. Tindakan pada dokumen tetap mengikuti validasi dan alur persetujuan asal.

<a id="turning-a-pivot-into-a-chart"></a>
### Mengubah pivot menjadi grafik

Pilih **Buat grafik** pada daftar, pivot atau grafik. Tinjau rekomendasi, pilih kategori dan pemecahan seri bila perlu, lalu atur ukuran, label, warna, legenda serta sumbu. Misalnya, gunakan batang untuk nilai pesanan dan garis pada sumbu kedua untuk jumlah pesanan. Hapus pengelompokan untuk menampilkan total. Pisahkan mata uang yang berbeda. Satuan yang tidak diketahui atau skala yang tidak sesuai dapat menghalangi penerapan grafik.

Pilih **Terapkan grafik**. Pilih nilai KPI, titik grafik, atau sel pivot untuk membuka dokumen yang sesuai di jendela utama. Daftar itu mengikuti filter kartu, filter dasbor yang berlaku, dan kelompok yang dipilih. Pakai jejak navigasi **Dasbor Saya** untuk kembali. **Tampilan awal** mengembalikan kartu ke tampilan tersimpan beserta filternya.

Untuk menampilkan satu angka, pilih **Buat grafik** dan ubah **Presentasi** ke **Kartu angka**. Pilih hitungan atau penjumlahan, format angka, ukuran teks, serta awalan atau akhiran bila perlu. Pratinjau mengikuti filter kartu. Untuk nilai uang atau kuantitas, pilih satu mata uang atau satuan lewat filter. Jika tidak ada dokumen yang cocok, hitungan tampil sebagai nol. Pilih panah di sebelah judul untuk mengatur kartu atau kembali ke tampilan awal. Ubah ukuran kartu lewat **Ubah tata letak**.

<a id="asking-about-dashboard-data"></a>
### Bertanya kepada asisten tentang data dasbor

Jika AI Assistant aktif, pilih satu perusahaan. Gunakan **Tanya AI** pada satu kartu, tandai beberapa kartu, atau kosongkan pilihan untuk menanyakan semua kartu yang memenuhi syarat. Asisten menerima angka per kelompok dan filter. Asisten dapat meminta agregat ERP lain yang berhak Anda baca di perusahaan yang sama. Jawaban menyertakan tautan ke sumber angka. Kartu yang tidak tersedia atau tidak didukung disebutkan terpisah.

Untuk data berkelompok yang memenuhi syarat, ERP membandingkan pembacaan terdahulu yang terverifikasi dengan pembacaan terbaru. Jika bukti lama kedaluwarsa atau tidak dapat diverifikasi lagi, hanya angka terkini yang tersedia. Selisih angka saja belum membuktikan transaksi mana yang menyebabkannya. Periksa dokumen sumber sebelum menarik kesimpulan.

Gunakan **Rancang dengan AI** meskipun dasbor masih kosong. Jelaskan kartu, filter, grafik dan tata letak yang diinginkan. Asisten menerima judul kartu dan pilihan menu. Periksa **Pratinjau**, lalu pilih **Terapkan** untuk menyimpan rancangan. Menutup pratinjau membiarkan susunan awal tetap utuh. Editor manual tetap bisa digunakan ketika asisten tidak tersedia.

<a id="preserve-chat-and-chatter"></a>
## Berkolaborasi di Chatter, Aktivitas, Discuss, dan Email Keluar

<a id="chatter-and-activities"></a>
### Chatter Dokumen & Aktivitas Terjadwal
Setiap dokumen bisnis utama (**Contacts**, Faktur, PO, SO, Transfer Gudang, Karyawan) dilengkapi panel **Chatter**:

* **Log note**: Mencatat memo internal yang hanya terlihat oleh pengguna internal (misalnya alasan penahanan kredit atau keterlambatan gudang).
* **Send message**: Mengirim pesan kepada pengikut dokumen sekaligus melampirkan berkas pendukung melalui unggah HTTP streaming (hingga 128 MiB per berkas secara bawaan, lengkap dengan pembatalan unggah dan pesan galat yang rapi).
* **Activity**: Menjadwalkan tindak lanjut (telepon, email, rapat, tugas, dengan atau tanpa tenggat waktu) langsung pada dokumen mana pun—termasuk Kontak—dan memantau tugas mendatang maupun terlambat dari ikon jam (**Activities**) di bilah atas.
* **Jejak Audit & Perubahan**: Perpindahan status dan perubahan field penting (seperti konfirmasi, posting, atau perubahan atasan) tercatat kronologis pada chatter agar mudah diaudit.

![Chatter dokumen menyimpan catatan internal, lampiran, aktivitas terjadwal, dan riwayat perubahan field secara kronologis.](../../../assets/user-manual/getting-started/chatter-log-note.webp)

<a id="discuss-workspace"></a>
### Ruang Kerja Discuss & Obrolan Cepat
Klik **Discuss** pada bilah navigasi atas (atau buka **Discuss** dari App Switcher) untuk perpesanan internal yang tersinkronisasi dengan pop-up obrolan cepat pada sesi dan perusahaan aktif Anda:

* **Pesan Langsung & Kanal Grup**: Klik **New message** lalu pilih satu rekan kerja untuk obrolan langsung, atau pilih beberapa rekan sekaligus dan beri nama grup.
* **Saved & Notifications**: Tandai pesan penting ke daftar **Saved**, lalu buka **Notifications** untuk melompat langsung ke percakapan atau dokumen bisnis terkait sesuai hak akses Anda.

![Ruang kerja Discuss menyatukan percakapan langsung, kanal grup, pesan belum dibaca, pesan tersimpan, dan notifikasi dokumen dalam satu tampilan.](../../../assets/user-manual/getting-started/discuss-workspace.webp)

<a id="outbound-email"></a>
### Mengirim Dokumen & Email Eksternal
* **Email Eksternal dari Chatter**: Pengguna dengan hak tulis pada dokumen dapat mengklik **Email…** di Chatter, memilih kontak penerima atau mengetik alamat email, melampirkan berkas dari dokumen tersebut, lalu mengklik **Queue email**.
* **Kirim Penawaran & Faktur via Email**: **Quotations** (draf/terkonfirmasi) dan **Customer Invoices** terposting menyediakan **Send by Email** yang otomatis melampirkan PDF dokumen terformat. Gunakan **Preview PDF** untuk memeriksa PDF persis sebelum masuk antrean kirim (jika dokumen diubah setelah pratinjau, buang draf lalu buka ulang agar PDF diperbarui).
* **Mengirim RFQ dan pesanan pembelian**. Klik **Send by Email** pada RFQ atau pesanan yang sudah dikonfirmasi untuk mengirim dokumen beserta PDF kepada pemasok. RFQ berstatus **RFQ Sent** begitu email masuk antrean.
* **Templat email, relay SMTP dan antrean**. Administrator dapat mengatur relay SMTP per perusahaan, menyunting **Document Email Templates** dalam bahasa penerima dengan `{document}`, `{total}` (total beserta mata uangnya), `{sender}` (pengguna yang mengirim), dan `{company}` (nama perusahaan), memantau pengiriman atau mencoba ulang lewat **Settings → Technical → Messaging → Outgoing Email / Outgoing Mail Queue**.
* **Notifikasi lewat email**. Pilih cara menerima kabar pesan baru di **My Preferences → Notifications**. Setelah administrator mengaktifkan **Send notifications by email** di **Settings → Technical → Messaging → Outgoing Mail Servers**, pengguna perusahaan itu yang memilih email menerima nama penulis, nama dokumen, isi pesan, dan tautannya. Untuk percakapan pribadi, email hanya memuat nama penulis dan tautan. Sistem tidak mengirim apa pun tentang dokumen yang tidak boleh lagi Anda baca. Balas pesan di ERPForAll, karena balasan email tidak masuk ke dokumen.
* **Nama pengirim dan tampilan email**. Penerima melihat **Sender name** dari relay, atau nama perusahaan Anda jika kolom itu kosong. Setiap email dokumen memuat teks yang disetujui sebagai teks biasa dan HTML sederhana. Gaya tata letak, jenis huruf, teks kepala, dan warna PDF lampiran mengikuti halaman **Document Layout** pada formulir perusahaan.
* **Email yang belum tiba**. Periksa status setiap alamat di bawah pesan Anda dalam Chatter untuk mengetahui apakah email terkirim, tertunda, atau gagal. Setelah penolakan sementara, sistem mencoba lagi selama sekitar lima jam. Jika pesan gagal dikirim atau ada kemungkinan tidak sampai, Anda menerima aktivitas pada dokumen terkait dengan alasan dan langkah berikutnya.

<a id="ai-workspace-safe-drafts"></a>
## Menggunakan AI Assistant, Canvas Studio, Saved Insights, dan Implementation Projects

Saat administrator telah mengonfigurasi penyedia AI di **Settings → Technical → AI**, pengguna berwenang dapat membuka **AI Assistant** dari bilah samping atau ikon dock di bilah atas:

1. **Percakapan & Balasan Terformat**: Buka **AI Assistant → Open AI Assistant** (atau dock samping mengambang) lalu tulis pertanyaan pada **Ask a question or describe a task…** (`Enter` untuk mengirim, `Shift+Enter` untuk baris baru). Balasan asisten ditampilkan dengan pemformatan terstruktur (judul, daftar, tabel, blok kode), tetap terikat pada akun dan perusahaan aktif Anda, serta menawarkan aksi ERP sesuai peran akses Anda.
2. **Canvas Studio**: Bekerja berdampingan dengan percakapan di **Canvas Studio** (tersedia **Enter focus mode** untuk layar penuh) menggunakan kartu pemula bawaan—**Analyze a trend**, **Draft a brief**, **Plan a rollout**, **Build a pivot**, **Prepare slides**, dan **Map a workflow**—untuk menyusun laporan, ringkasan, pivot, maupun alur visual langsung dari data ERP.
3. **Saved Insights** (**AI Assistant → Saved Insights**): Simpan laporan dan dasbor Canvas agar dapat dibuka ulang kapan saja, dan bagikan secara opsional ke grup akses tertentu lewat **Share with group**.
4. **Implementation Projects & Steps** (**AI Assistant → Implementation Projects / Implementation Steps**): Merencanakan serta melacak tahapan proyek implementasi beserta penanggung jawabnya lintas departemen.
5. **Kebijakan Draf Aman**: Asisten AI sepenuhnya mematuhi hak akses ERP Anda dan tidak pernah memposting jurnal atau mengonfirmasi pesanan secara otomatis. Setiap usulan draf dokumen dibuka di form ERP standar untuk Anda tinjau dan simpan sendiri.

![Ruang kerja penuh AI Assistant memadukan percakapan terformat, kartu pemula Canvas Studio, Saved Insights, dan Implementation Projects sesuai konteks perusahaan aktif.](../../../assets/user-manual/getting-started/ai-assistant-canvas.webp)

<a id="failure-recovery"></a>
## Menangani Kegagalan Validasi dan Simpan

* **Penandaan Field Wajib**: Jika Anda mengklik **Save** saat field wajib masih kosong, form akan menyorot field tersebut dan memindahkan fokus otomatis ke field pertama yang bermasalah. Lengkapi nilainya lalu klik **Save** kembali.
* **Gangguan Jaringan Saat Menyimpan**: Bila koneksi terputus saat menyimpan, muat ulang halaman terlebih dahulu untuk memastikan apakah data sudah tersimpan sebelum mengirim ulang agar tidak terjadi duplikasi.
* **Penolakan Akses**: Jika suatu menu atau tombol ditolak karena izin, periksa perusahaan aktif di pojok kanan atas serta peran pengguna di **Settings → Users & Companies → Users**.
