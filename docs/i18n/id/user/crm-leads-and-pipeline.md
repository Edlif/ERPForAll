---
schema: 1
id: user/crm-leads-and-pipeline
title: "CRM: Prospek (Leads), Pipeline, Peluang, Prakiraan, dan Penawaran"
description: "Mencatat dan memberi skor prospek dari CRM Overview, mengelola peluang lintas tahap pipeline, mengatur aturan penugasan & skor, memantau prakiraan dan kuota, serta membuat Penawaran Penjualan langsung dari peluang."
audience: "functional"
kind: "task"
module: "crm"
version: "next"
lang: "id"
source_hash: "7cfd0cff19f4a22b92f88e19f7c59c1e3b486e5d1d7d87e5a514d2fa767582c8"
models: []
rpc: []
spec_ids: []
---
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# CRM: Prospek (Leads), Pipeline, Peluang, Prakiraan, dan Penawaran

Aplikasi **CRM** (`crm` dan `sale_crm`) mengelola corong pra-penjualan dari pertanyaan masuk pertama hingga penawaran dimenangkan: mencatat prospek dari **CRM Overview**, mengkualifikasi serta memberi skor peluang lintas tahap pipeline yang dapat disesuaikan, memantau kuota dan laporan konversi, serta membuat **Penawaran Penjualan (Sales Quotations)** langsung dari peluang.

<a id="before-starting"></a>
## Prasyarat dan Peran

* **Salesperson (`sales_team.group_sale_salesman`)**: Membuka **CRM Overview**, mengirim prospek baru, mengelola prospek dan peluang pada tahap pipeline, menautkan **Business Accounts** dan **Contacts**, serta membuat penawaran dari peluang.
* **Sales Manager (`sales_team.group_sale_manager`)**: Mengatur **Pipelines**, **Stages**, **Sales Teams**, **Loss Reasons**, **Assignment and Scoring Rules**, dan **Sales Quotas** di **CRM → Configuration**, serta meninjau laporan prakiraan dan konversi tim.

<a id="crm-overview-and-submit-lead"></a>
## Memulai dari CRM Overview dan Mengirim Prospek

Mengklik **CRM** di bilah samping langsung membuka **CRM Overview** (`CRM → Overview`) sebagai dasbor operasional bagi setiap tenaga penjual:

1. Tinjau kartu ringkasan langsung **Open leads**, **Open opportunities**, dan **Follow-ups due**, berdampingan dengan ringkasan **Pipeline by stage** per pipeline dan daftar **My follow-ups**.
2. Klik **+ Submit Lead** langsung di header **CRM Overview** untuk membuka dialog wizard **Submit Lead** tanpa meninggalkan dasbor:
   * Isi **Enquiry or lead name**, serta opsional **Business Name**, **Contact Name**, **Email**, dan **Phone**.
   * Pastikan **Company**, pilih **Source**, **Region**, dan **Next Step**, lalu isi teks pertanyaan pelanggan di **Internal Notes**. Setelah itu klik **Submit Lead**.
3. ERPForAll langsung mencatat prospek tersebut, menjalankan **Assignment and Scoring Rules** aktif untuk menghitung **Lead Score** serta menetapkan **Sales Team**, lalu memperbarui angka dasbor. **Source** dengan nama yang sama dengan sumber kampanye yang sudah ada ikut dihitung di **Campaign Attribution**.

![CRM Overview menyatukan penghitung prospek dan peluang terbuka, ringkasan tahap pipeline, tindak lanjut pribadi, serta tombol Submit Lead satu klik.](../../../assets/user-manual/sales/crm-overview.webp)

<a id="pipeline-and-opportunities"></a>
## Mengkualifikasi Prospek dan Mengelola Pipeline

1. Buka **CRM → Leads** untuk menyaring pertanyaan masuk berdasarkan **Lead Score**, **Source**, **Sales Team**, dan **Next Activity**. Ubah prospek terkualifikasi menjadi peluang agar masuk ke pipeline penjualan. Daftar dibuka dengan filter **Open**. Pilih **Lost** untuk menemukan dan membuka kembali prospek yang kalah.
   * Catat data calon pelanggan sebelum kontaknya dibuat: **Mobile** di dekat **Phone**, serta alamat, **Salutation**, **Job Title**, dan **Website** di tab **Contact Details**. **Priority** menandai mana yang perlu didahulukan. Nilainya tidak mengubah **Lead Score** maupun penugasan. Filter **High Priority** menampilkan prospek dengan prioritas High atau Urgent.
   * **Qualify** menyalin data tersebut ke pelanggan baru. **Create Business Customer** membuat data perusahaan dan, jika nama kontak diisi, narahubungnya. Perusahaan, serta narahubungnya jika ada, memakai email, telepon, dan alamat dari prospek sehingga penawaran untuk perusahaan sudah memiliki penerima. Situs web disimpan pada perusahaan, sedangkan nomor ponsel, jabatan, dan sapaan disimpan pada narahubung. Tanpa narahubung, nomor ponsel disimpan pada perusahaan, sedangkan jabatan dan sapaan tetap tersimpan di peluang. **Use Existing Customer** tidak pernah mengubah kontak yang sudah ada. Datanya tetap tersimpan di peluang. Perubahan berikutnya di tab **Contact Details** tidak mengubah data pelanggan.
   * **Qualify** mengusulkan kontak yang sudah ada jika email, nomor telepon, atau nomor ponselnya sama dengan data prospek.
2. Buka **CRM → Pipeline** (atau **CRM → All Opportunities**) untuk mengelola kesepakatan aktif melalui tampilan **Kanban**, **List**, **Pivot**, dan **Graph**:
   * Pantau **Expected Revenue**, **Probability**, **Stage** (misalnya *Prospecting*, *Qualification*, *Proposal*, *Negotiation*), **Expected Close**, dan **Salesperson**.
   * Tautkan setiap kesepakatan ke **Business Account** (**CRM → Business Accounts**) dan **Contacts** (**CRM → Contacts**) agar penawaran dan faktur berbagi data master yang rapi.
   * Simpan teks pertanyaan dan hasil penggalian kebutuhan di **Internal Notes**, tab pertama pada prospek maupun peluang. Catatan tetap ada setelah prospek dikualifikasi. Penawaran tidak menyalinnya sehingga pelanggan tidak melihatnya.
   * Tenaga penjual yang diberi prospek atau peluang otomatis menjadi pengikutnya dan menerima notifikasi *Assigned to you* beserta namanya, kecuali jika ia mengambilnya sendiri. Hal yang sama berlaku untuk prospek yang diberikan oleh aturan penugasan. Prospek dari berkas impor, serta prospek dalam satu perubahan untuk lebih dari 4096 prospek sekaligus, mendapat pengikut tanpa notifikasi untuk masing-masing prospek. Tenaga penjual sebelumnya berhenti mengikuti, kecuali jika ia boleh melihat semua prospek.
   * Gunakan **Chatter** dan **Activities** pada prospek atau peluang untuk mencatat hasil panggilan, menjadwalkan tindak lanjut, serta melampirkan proposal (mendukung unggah HTTP streaming hingga 128 MiB).
   * Gunakan **Actions → Duplicate** untuk menyiapkan transaksi serupa. Salinan berada di tahap pertama dan terbuka dengan pelanggan, kontak, nilai, dan catatan internal yang sama, tanpa hasil akhir peluang semula.
   * **Mark Won** dan **Mark Lost** membiarkan peluang di tahap tempat hasilnya diputuskan. Hasil akhir dicatat terpisah dari tahap, jadi tidak ada tahap khusus untuk peluang yang menang. **Pipeline** dibuka dengan filter **Open** yang menyembunyikan peluang yang sudah ditutup. Pilih **Won** untuk ikut menampilkan peluang yang menang di tahap kemenangannya, lalu hapus **Open** jika hanya ingin melihat yang menang. Peluang yang sudah ditutup tidak bisa digeser ke tahap lain. Pilih **Reopen** terlebih dahulu. Untuk melihat satu kolom per hasil akhir, hapus filternya lalu pakai **Group By → Outcome**. Favorit yang disimpan sebagai pencarian bawaan menggantikan filter **Open**. Sertakan **Open** di dalamnya agar peluang yang sudah ditutup tetap tersembunyi.
   * **CRM → Reporting → Pipeline Analysis** menghitung peluang yang terbuka, menang, dan kalah per tahap sehingga terlihat di tahap mana peluang diputuskan.
3. Minta **Sales Manager** menghapus data duplikat, uji coba atau spam agar tidak memengaruhi tingkat konversi dan kemenangan. Buka kembali peluang yang sudah dimenangkan sebelum menghapusnya. Jika sudah tertaut ke penawaran atau pesanan, tandai **Lost** karena peluang tidak bisa dihapus.
4. **Mark Lost** membuka dialog. Pilih **Loss Reason** dari daftar, lalu tambahkan catatan jika perlu penjelasan. Tab **Outcome** kemudian menampilkan **Loss Reason**, yang bisa dicari dan dikelompokkan, serta **Closing Reason**, yaitu teks alasan dan catatan pada saat itu. Untuk mengoreksi alasan, pilih **Reopen** lalu tandai kalah sekali lagi. Tanggal penutupannya menjadi tanggal yang baru. Peluang yang kalah sebelum daftar ini tersedia tetap menyimpan teksnya, tanpa **Loss Reason**.
5. Peluang yang menang atau kalah mempertahankan dasar keputusannya: pelanggan, pipeline, tahap, mata uang dan nilai transaksi, perkiraan pendapatan, probabilitas, kategori prakiraan, serta **Expected Close**. Data lain tetap bisa diubah, misalnya **Next Step**, **Internal Notes**, peran kontak, tag, dan kolom dari aplikasi lain. Tanggal penutupan tidak bergeser. Pada peluang yang menang, **Sales Manager** juga bisa mengoreksi **Sales Team** dan tenaga penjual yang berhak atas hasilnya. Tanggal penutupan dan nilai kemenangan tetap sama. Untuk koreksi lain, pilih **Reopen**. Kemenangan berikutnya akan dihitung pada tanggal yang baru.

![CRM Pipeline melacak peluang terbuka, pelanggan, tahap, perkiraan pendapatan, tanggal penutupan, dan status kesepakatan pada tampilan daftar maupun kanban.](../../../assets/user-manual/sales/crm-pipeline.webp)

<a id="quotations-from-opportunities"></a>
## Membuat Penawaran Penjualan dari Peluang

Saat `sale_crm` terpasang, tenaga penjual dapat mengubah peluang aktif langsung menjadi penawaran komersial:

1. Buka peluang di **CRM → Pipeline** (atau **All Opportunities**) lalu klik **New Quotation**.
2. ERPForAll membuka **Sales Quotation** baru yang sudah terisi pelanggan, perusahaan, tim penjualan, dan tenaga penjual dari peluang tersebut. Penawaran baru tersimpan, mendapat nomor, dan muncul di peluang setelah Anda memilih **Save**. Jika Anda meninggalkan halaman tanpa mengubah apa pun, atau memilih **Discard**, tidak ada yang tersimpan.
3. Tambahkan baris produk, terapkan daftar harga atau template penawaran, lalu konfirmasi pesanan saat disepakati (lihat [Penawaran Penjualan, Pengiriman, Penagihan Faktur, dan Retur](work-with-customers.md)).
4. Kembali ke peluang kapan saja untuk memantau penawaran tertaut melalui tombol pintarnya, lalu tandai **Won** saat menang, atau **Lost** dengan **Loss Reason** saat kalah. Konfirmasi penawaran tertaut mengubah status peluang menjadi **Won**, termasuk jika sebelumnya **Lost**.
5. Penugasan ulang peluang tidak mengubah tenaga penjual yang tercantum pada penawaran. Ubah juga **Salesperson** pada penawaran jika pemilik baru perlu melanjutkannya. Sebelum itu, tenaga penjual lama masih dapat mengonfirmasi atau membatalkan penawaran sehingga status peluang ikut berubah.

<a id="rules-and-reporting"></a>
## Aturan Penugasan, Kuota, dan Pelaporan CRM

* **Assignment and Scoring Rules** (**CRM → Configuration → Assignment and Scoring Rules**): Tetapkan aturan berurutan berdasarkan **Lead Source** dan **Region** untuk menugaskan prospek secara otomatis ke **Sales Team** dan menambahkan **Score Points**. Aturan berlaku untuk prospek tanpa tim dan tenaga penjual. Jika prospek sudah menyebut tim, hanya aturan tim tersebut yang dapat menugaskannya.
* **Pipelines, Stages & Quotas** (**CRM → Configuration**): Sesuaikan **Pipelines**, **Stages**, **Sales Teams**, dan **Sales Quotas** berkala.
* **Loss Reasons** (**CRM → Configuration → Loss Reasons**): Kelola daftar alasan yang dipilih tenaga penjual saat peluang kalah. Daftar ini berlaku untuk semua perusahaan dan awalnya berisi *Price*, *Competitor chosen*, *No budget*, *No response*, *Requirements not met*, dan *Postponed*. Tambahkan, ubah nama, dan urutkan alasan sesuai kebutuhan. Pembaruan aplikasi tidak mengembalikannya ke isi awal. Alasan tidak bisa dihapus. Arsipkan alasan yang tidak dipakai lagi, dan peluang yang kalah karena alasan itu tetap menyimpannya.
* **CRM Reporting** (**CRM → Reporting**): Pantau kinerja komersial melalui **Sales Forecast**, **Quota Attainment**, **Pipeline Analysis**, **Sales Conversion**, **Lost Opportunities**, **Time in Stage**, dan **Forecast Changes**. Pivot dan grafik **Lost Opportunities** menghitung kekalahan per **Loss Reason**. Pada daftar prospek dan peluang lainnya, gunakan **Group By → Loss Reason**.

![Assignment and Scoring Rules merutekan prospek masuk ke tim penjualan secara otomatis sekaligus menghitung skor prospek berdasarkan sumber dan wilayah.](../../../assets/user-manual/sales/crm-lead-rules.webp)

<a id="troubleshooting"></a>
## Mengatasi Kendala Alur Kerja CRM

* **Prospek Tidak Tertugas Otomatis**: Buka **CRM → Configuration → Assignment and Scoring Rules**, pastikan aturan berstatus **Active**, serta periksa **Sequence**, **Match Lead Source**, dan **Match Region**. Prospek yang dibuat dengan **Salesperson** atau **Sales Team** lain tetap mengikuti pilihan tersebut.
* **Menu CRM Tidak Muncul**: Pastikan addon `crm` (dan `sale_crm`) sudah terpasang serta akun pengguna memiliki minimal peran **Salesperson** di **Settings → Users & Companies → Users**.
