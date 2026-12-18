# Rancangan offset panel Linux (Issue #5)

Status: proposal desain, belum diimplementasikan.

## Tujuan

Notch X11/XWayland harus memiliki anchor vertikal yang sama pada startup, perubahan ukuran, animasi buka/tutup, dan perubahan DPI. Offset panel tidak boleh kembali ke `monitor_y` hanya karena `request_inner_size()` atau `ScaleFactorChanged` diproses.

## Batasan

- Backend Linux saat ini adalah X11/XWayland; `winit` belum menyediakan API layer-shell.
- Tinggi panel GNOME tidak dapat dideteksi secara portabel dari klien XWayland. `_NET_WORKAREA` boleh dipakai sebagai heuristik, tetapi tidak boleh menjadi satu-satunya sumber kebenaran.
- GNOME tidak wajib menyediakan protokol `zwlr_layer_shell_v1`; dukungan native Wayland karena itu harus bersifat capability-based dan memiliki fallback XWayland.

## Kontrak posisi X11/XWayland

Tambahkan konfigurasi global berikut:

```text
panel_offset=0
```

Nilainya adalah integer **piksel koordinat monitor X11**, bukan ukuran UI logical. Contoh untuk panel GNOME sekitar 32 px:

```text
panel_offset=32
```

Sediakan override environment dengan prioritas lebih tinggi:

```text
NOTCHY_PANEL_OFFSET=32
```

Alasan memakai piksel koordinat monitor:

- `MonitorHandle::position()` dan `size()` dipakai untuk geometri `PhysicalPosition`/`PhysicalSize`.
- Tinggi panel adalah geometri layar compositor, bukan ukuran font atau kanvas UI.
- Offset tetap 32 px ketika `scale_factor` berubah; offset tidak ikut membesar menjadi `32 * 1.667` dan tidak bergeser saat window berpindah antar monitor.

Default tetap `0` agar perilaku pengguna yang tidak mengatur panel tidak berubah. Mode `auto` dapat ditambahkan kemudian sebagai heuristik `_NET_WORKAREA`, selalu dengan fallback ke nilai manual/0.

### Invariant geometri

Untuk monitor aktif `m`, ukuran window fisik `size`, dan offset `o`:

```text
x = m.position.x + (m.size.width - size.width) / 2
y = m.position.y + o
```

Semua jalur yang mengubah geometri notch wajib memakai fungsi yang sama. Tidak boleh ada lagi assignment langsung ke `my` di jalur resize atau DPI.

Monitor anchor dipilih dengan urutan:

1. monitor tempat notch sedang berada (`current_monitor()`), jika tersedia;
2. monitor utama saat startup atau ketika current monitor belum tersedia.

Snapshot monitor dipakai selama satu operasi geometri agar `x`, `y`, dan ukuran berasal dari monitor yang sama.

## Perubahan kode yang direncanakan

### 1. Model konfigurasi

Tambahkan `panel_offset: i32` ke `Cfg` dan `App` atau ke struct placement khusus. Parse `panel_offset` dari `pip.cfg`, lalu override dengan `NOTCHY_PANEL_OFFSET`. Clamp nilai ke rentang aman, misalnya `0..=4096`, dan dokumentasikan unitnya.

`save_cfg()` menulis nilai tersebut agar konfigurasi tidak hilang. Konfigurasi panel tidak boleh ikut berubah ketika PiP dipindah atau di-resize.

### 2. Satu sumber kebenaran placement

Tambahkan tipe konseptual berikut di jalur platform/common:

```rust
struct NotchPlacement {
    panel_offset_px: i32,
    monitor: MonitorSnapshot,
}

fn notch_position(monitor: &MonitorSnapshot, size: PhysicalSize<u32>, offset_px: i32)
    -> PhysicalPosition<i32>
{
    PhysicalPosition::new(
        monitor.x + (monitor.width - size.width as i32) / 2,
        monitor.y + offset_px,
    )
}
```

Nama dan lokasi final boleh mengikuti struktur yang sudah ada, tetapi helper ini harus dipakai oleh:

- `resumed()` / startup;
- `sync_notch_size()` atau penggantinya;
- `ScaleFactorChanged`;
- `Resized`;
- perpindahan monitor atau pemulihan posisi setelah compositor mengubah geometri.

### 3. Terapkan ukuran dan posisi sebagai satu operasi X11

Untuk Linux/X11, tambahkan helper platform khusus notch yang mengirim satu `ConfigureWindow` X11 berisi `x`, `y`, `width`, dan `height` sekaligus melalui `x11rb`. Tujuannya menghindari urutan:

```text
request_inner_size()
set_outer_position()
```

karena compositor dapat mengambil sampel di antara dua request tersebut.

Helper tersebut harus:

- menghitung posisi dengan `panel_offset_px`;
- mengirim satu request konfigurasi untuk ukuran dan posisi;
- tidak mengubah posisi pada `WindowEvent::Resized` secara terpisah;
- membatasi request hanya ketika geometri target berubah;
- mempertahankan `WindowType::Dock`, state always-on-top, dan input hint yang sudah ada.

Pada Windows, jalur existing tetap memakai API winit/Windows; offset panel Linux tidak boleh memengaruhi perilaku Windows.

### 4. Sinkronisasi render dan event

`sync_notch_size()` diubah menjadi `sync_notch_geometry()` yang menghitung ukuran outer window target dan posisi target dari snapshot monitor yang sama. Handler `Resized` hanya memperbarui pixmap berdasarkan ukuran aktual dan meminta redraw; handler tersebut tidak boleh mengembalikan posisi ke `monitor_y`.

Saat DPI berubah:

1. hitung ukuran logical lama dari `pm / old_scale`;
2. perbarui `w.s` dan buat pixmap fisik baru;
3. pilih monitor aktif yang sama;
4. hitung ukuran fisik baru;
5. terapkan `x/y/width/height` dengan offset panel yang sama dalam satu operasi;
6. render ulang.

`panel_offset_px` tidak dikalikan dengan `w.s`. Yang berubah karena DPI hanya ukuran fisik kanvas/window dan skala render.

Saat animasi buka/tutup, posisi pusat dan offset tetap sama. Jika ukuran outer window perlu berubah untuk mengatasi input container Sway, perubahan itu tetap dikirim melalui operasi geometri gabungan, bukan resize lalu reposition terpisah.

## Auto-detection yang aman

Deteksi otomatis panel bukan default karena hasilnya berbeda antar compositor. Jika nanti ditambahkan:

- baca `_NET_WORKAREA` hanya pada backend X11;
- cocokkan workarea dengan monitor aktif berdasarkan overlap/koordinat;
- gunakan `max(0, workarea.y - monitor.y)` sebagai kandidat;
- jika property tidak ada, ambigu, atau tidak konsisten, gunakan `panel_offset` manual;
- log mode dan nilai yang dipilih pada debug level, tanpa membuat aplikasi gagal.

`XDG_CURRENT_DESKTOP=GNOME` hanya boleh menjadi petunjuk untuk memilih heuristik, bukan bukti tinggi panel.

## Backend native Wayland jangka panjang

Buat abstraksi backend overlay Linux sebelum menambahkan implementasi baru:

```text
OverlayBackend
  - create_notch
  - set_geometry / set_state
  - set_input_region
  - present
  - request_redraw
```

Implementasi X11/XWayland menjadi backend pertama. Implementasi Wayland berikutnya memakai `zwlr_layer_shell_v1` melalui crate/protokol Wayland yang dipilih setelah verifikasi versi dependency.

Kontrak layer-shell yang diharapkan:

- surface pada layer `top`;
- anchor `top`, tanpa anchor horizontal agar tetap terpusat;
- `margin(top) = panel_offset`;
- `exclusive_zone = 0`, karena notch tidak boleh mengambil ruang panel;
- ukuran surface mengikuti state notch;
- `wl_surface.set_input_region` mengikuti bentuk notch dan area hover peek;
- setiap perubahan ukuran, margin, input region, dan buffer dikirim dalam satu commit surface.

Deteksi capability wajib dilakukan sebelum memilih backend. Jika compositor tidak mengiklankan `zwlr_layer_shell_v1`, gunakan XWayland bila `DISPLAY` tersedia dan tampilkan pesan yang menjelaskan fallback. GNOME native Wayland kemungkinan memerlukan dukungan Shell/extension khusus; jangan menganggap semua sesi Wayland mendukung layer-shell.

## Acceptance criteria implementasi

1. Dengan `panel_offset=32`, posisi startup notch adalah `monitor_y + 32`.
2. Expand/collapse tidak pernah mengembalikan notch ke `monitor_y`.
3. Perubahan ukuran dan reposition X11 dikirim sebagai satu operasi geometri.
4. `ScaleFactorChanged` mempertahankan offset absolut 32 px dan hanya mengubah ukuran fisik sesuai skala baru.
5. Handler `Resized` tidak melakukan reposition kedua yang dapat menyebabkan lompatan.
6. Perpindahan monitor mempertahankan offset dan menghitung ulang pusat berdasarkan monitor tujuan.
7. Default tanpa konfigurasi tetap `panel_offset=0`.
8. Windows tidak terpengaruh oleh konfigurasi offset Linux.
9. Dokumentasi menjelaskan unit piksel, fallback XWayland, keterbatasan auto-detection, dan status native Wayland.
10. Uji regresi mencakup parser konfigurasi, rumus posisi, prioritas environment, clamp nilai, dan tidak adanya perubahan perilaku default.

## Rencana validasi

- `cargo fmt --check`
- `cargo check --locked`
- `cargo test --locked`
- Uji manual X11: startup, hover expand/collapse, peek, monitor kedua, dan perubahan DPI.
- Uji manual GNOME Wayland/XWayland dengan `panel_offset=32`: catat geometri window selama resize untuk memastikan tidak ada frame pada `y=monitor_y`.
- Uji manual Sway/XWayland: pastikan input region dan hover peek tetap bekerja setelah geometri dinamis.
- Jika backend layer-shell dibuat, uji capability detection pada compositor yang mendukung dan tidak mendukung `zwlr_layer_shell_v1`.
