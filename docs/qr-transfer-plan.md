# Plan: transfer file via QR (dua arah)

## Tujuan

Kirim file PC ↔ HP lewat browser HP, tanpa install app, di jaringan lokal.

## Alur

1. Halaman Shelf → tombol **QR** di header (aktif juga saat shelf kosong, untuk menerima file).
2. notchy menyalakan HTTP server, notch menampilkan panel QR berisi `http://<ip-lan>:<port>/<token>/`.
3. HP scan → satu halaman web berisi:
   - daftar file di shelf, tiap file bisa di-download;
   - tombol upload (boleh banyak file) dengan progress.
4. File dari HP disimpan ke `Downloads/Notchy/` lalu otomatis masuk shelf.
5. Tombol **Tutup** mematikan server.

Satu QR melayani dua arah, jadi tidak perlu mode kirim/terima.

## Batasan v1

- Yang dibagikan: semua **file** di shelf saat QR dibuka (folder dilewati). File yang ditambahkan sesudahnya butuh QR baru.
- Tanpa HTTPS, resume, zip folder, dan pilih file satu per satu.
- HP dan PC harus satu jaringan, dan jaringannya mengizinkan antar-perangkat (WiFi tamu biasanya tidak).

## Desain teknis

### Modul baru: `src/share.rs`

Tidak bergantung pada UI, jadi bisa dites sendiri.

```text
Share::start(files: Vec<PathBuf>, dest: PathBuf, state: State) -> io::Result<Share>
Share { url, qr, status: Arc<Mutex<Status>>, stop: Arc<AtomicBool> }
Drop for Share  -> set stop
```

- **IP LAN:** `UdpSocket::bind("0.0.0.0:0")` + `connect` ke alamat publik, baca `local_addr()` (tidak mengirim paket). Gagal → panel menampilkan "Tidak ada jaringan".
- **Port:** `0` (dipilih OS).
- **Token:** 16 byte acak dari `getrandom`, ditulis hex.
- **Thread:** listener non-blocking yang mengecek `stop` tiap ~50 ms; satu thread per koneksi, maksimal 8. Loop baca/tulis chunk 64 KB juga mengecek `stop`.

### Endpoint

| Method & path | Fungsi |
| --- | --- |
| `GET /<token>/` | halaman HTML (ditanam di binary via `include_str!`) |
| `GET /<token>/f/<index>` | download, `Content-Disposition: attachment; filename*=UTF-8''...` |
| `PUT /<token>/u?name=<nama>` | upload, body = isi file mentah |
| lainnya | 404 |

Upload memakai `XMLHttpRequest` dengan body file mentah (bukan form multipart): parser di Rust jadi cukup baca header + `Content-Length`, dan progress upload tetap ada.

### Keamanan dan ketahanan

- Token salah → 404. Download hanya lewat index ke daftar file, tidak pernah menerima path dari client.
- Nama upload disanitasi: buang pemisah path, `..`, karakter terlarang Windows, nama reserved (`CON`, `NUL`, ...), batasi panjang.
- Tidak menimpa file: `foto.jpg` → `foto (1).jpg`. Tulis ke `.part`, rename setelah lengkap, hapus kalau putus.
- Header maksimal 8 KB, `Content-Length` wajib, read/write timeout 30 detik.
- `Cargo.toml` memakai `panic = "abort"`: satu panic di thread server mematikan seluruh app. Tidak boleh ada `unwrap`/indexing tanpa cek pada data dari jaringan.
- Server mati saat panel ditutup, app keluar, atau 5 menit tanpa request (transfer berjalan tidak dihitung idle).

### UI (`src/main.rs`)

- `App.share: Option<Share>`.
- Tombol QR di header Shelf (`lay::head_btn`), hint lama digeser ke kiri seperti di Clipboard.
- Panel QR menggantikan isi halaman; panah, page dots, dan scroll ganti halaman nonaktif.
  - Ukuran baru `QRV = (460, 198)`, masih muat di `WIN_H = 224`.
  - QR hitam di atas kotak putih dengan quiet zone, modul 4 px logical (~150 px).
  - Kanan: URL, status ("Menunggu", "Mengirim x 40%", "Diterima y"), tombol Tutup.
- `expanded()` bernilai true selama `share` ada, supaya notch tidak menutup saat user sedang memegang HP.
- `about_to_wait`: masukkan status share ke hash redraw, dan tutup panel kalau server sudah berhenti.

### Dependensi

- `qrcodegen` (encoder QR murni Rust, tanpa dependensi).
- `getrandom`.

Cek versi terbaru di crates.io saat implementasi.

## Tahapan

| # | Isi | Selesai kalau |
| --- | --- | --- |
| 1 | `share.rs`: server, halaman, download | test loopback: download byte-identik, token salah 404 |
| 2 | Upload | test: sanitasi nama, tidak menimpa, upload putus tidak menyisakan file |
| 3 | UI tombol + panel QR | `cargo run`, scan dari HP, panel tidak menutup sendiri |
| 4 | README, uji manual | checklist di bawah lolos |

## Uji manual

- Android (Chrome) dan iPhone (Safari): download dan upload.
- File > 1 GB: RAM tetap rendah.
- Nama file non-ASCII.
- Tutup panel di tengah transfer.
- Windows: dialog Firewall saat pertama kali (izinkan jaringan Private).
- Linux: kalau `ufw`/`firewalld` aktif, port acak bisa terblokir; catat di README.

## Risiko

- PC dengan VPN atau banyak adapter bisa mendapat IP yang salah. v1: URL ditampilkan supaya kelihatan; pilihan adapter menyusul kalau perlu.
- HTTP polos: orang di jaringan yang sama bisa menyadap. Jangan dipakai di WiFi publik.
