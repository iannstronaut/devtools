<p align="center">
  <img src="./ic_app.png" alt="Devtools Logo" width="96" />
</p>

<h1 align="center">Devtools</h1>

<p align="center">
  Aplikasi desktop native berbasis <strong>Rust</strong> (<code>egui</code> / <code>eframe</code>) bergaya <strong>XAMPP / Laragon</strong> untuk mengelola layanan development lokal — ringan, portable, tanpa Node.js/Electron.
</p>

---

## Layanan yang Didukung

| Layanan           | Versi Portable Bawaan                     | Port Default    | Fitur Utama                                                                                                                                                         |
| :---------------- | :---------------------------------------- | :-------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **PostgreSQL**    | `17.12-2`, `18.7-2`, `16.16-2`, `15.20-2` | `5432`          | Auto-download EnterpriseDB, auto-`initdb` (`UTF8`, `scram-sha-256`), sync password online/offline, multi-instance, quick `psql`, & **built-in SQL Query Workbench** |
| **Elasticsearch** | `8.18.2`, `9.0.5`, `8.17.8`               | `9200` / `9300` | Auto-download portable (bundled JDK), konfigurasi JVM Heap (`512M`/`1024M`/`2048M`), dev mode HTTP (`xpack.security.enabled: false`), single-node cluster           |
| **Kibana**        | `8.18.2`, `9.0.5`, `8.17.8`               | `5601`          | Auto-download portable (bundled Node.js), ekstraksi Windows long-path safe (`\\?\`), auto-sync URL & auto-start pasangan Elasticsearch, auto encryption key         |

---

## Fitur Utama

- **Services Control Panel**
  - Kelola banyak instance (**PostgreSQL**, **Elasticsearch**, **Kibana**) dengan filter per layanan, `Start All`, `Stop All`, `Start`/`Stop`/`Restart`, dan menu `+ New Service`.
  - Tombol cepat: salin URL koneksi, buka `psql` terminal, buka **SQL Query**, buka **Elasticsearch API / Kibana Dashboard** di browser, buka folder data, dan cek log per service.
- **Built-in SQL Query Workbench (PostgreSQL)**
  - Klien PostgreSQL native Rust (`postgres` crate) berjalan asynchronous tanpa membekukan UI.
  - Editor SQL monospace dengan shortcut **`Ctrl+Enter`**, multi-statement SQL (`;`), **Tables & Views Popover** dengan pencarian + panel samping opsional yang bisa di-resize, **Snippets**, **History** (30 query terakhir), tampilan `NULL`, klik sel untuk salin, dan **Copy CSV**.
- **Auto-Download Portable & Custom Local Path**
  - Unduh & ekstrak binary resmi langsung dari aplikasi dengan progress bar, kecepatan download (MB/s), dan tombol _Cancel_.
  - Atau pilih instalasi lokal yang sudah ada lewat dialog folder Windows (_Browse_) dan tombol **Auto-Detect**.
- **Settings Terpadu & Auto-Sync**
  - Switcher langsung di halaman **Settings** untuk semua instance (**PostgreSQL**, **Elasticsearch**, **Kibana**).
  - Perubahan password PostgreSQL langsung diterapkan ke cluster (baik saat _Running_ via `ALTER USER` maupun saat _Stopped_ via single-user mode).
  - Perubahan host/port/HTTPS Elasticsearch otomatis menyinkronkan konfigurasi `kibana.yml` pada instance Kibana yang terhubung.
- **Live Log Viewer**
  - Streaming output `stdout`/`stderr` seluruh service secara real-time dengan pewarnaan level (`INFO`, `OK`, `WARN`, `ERR`), filter sumber & level, pencarian, _Auto-scroll_, _Copy_, _Clear_, dan penyimpanan otomatis ke folder `runtime/logs/`.
- **Desain Modern, Compact & Elegan**
  - Tema gelap _Obsidian/Zinc_, **Phosphor vector icons** (`egui-phosphor`), logo & taskbar icon native dari `ic_app.png`, serta eksekusi proses background tanpa jendela console berkedip (`CREATE_NO_WINDOW`) dan shutdown bersih (_process tree kill_).

---

## Prasyarat

- **Windows 10 / 11 (x64)**
- **Rust Toolchain** (`rustc` & `cargo`, disarankan Rust 1.85+ / Edition 2024)
- **Visual Studio Build Tools (MSVC)** untuk kompilasi di Windows
- Koneksi internet untuk fitur _Auto-Download Portable_ (tidak wajib jika memakai _Custom Local Path_)

---

## Cara Menjalankan & Build

```powershell
# 1. Masuk ke folder proyek
cd D:\Project\Learn\devtools

# 2. Jalankan dalam mode development
cargo run

# 3. Jalankan seluruh unit & integration test
cargo test

# 4. Build satu file executable ringan (release)
cargo build --release
# Output: target\release\devtools.exe
```

---

## Panduan Singkat Penggunaan

1. **PostgreSQL & SQL Query**
   - Buka tab **Services**, klik **Download 17.12-2** pada kartu PostgreSQL (atau pilih _Custom Local Path_ di tab **Settings**).
   - Klik **Init & Start** — Devtools otomatis menjalankan `initdb` lalu menyalakan PostgreSQL di port `5432`.
   - Klik icon **`</>`** pada kartu PostgreSQL (atau tab **SQL Query** di sidebar) untuk menjalankan query SQL langsung dengan `Ctrl+Enter`.
2. **Elasticsearch & Kibana**
   - Klik **Download 8.18.2** pada kartu **Elasticsearch 8** dan **Kibana 8**.
   - Klik **Start** pada **Kibana** (atau **Start All**) — Devtools otomatis menyalakan **Elasticsearch** pasangannya terlebih dahulu, menunggu port `9200` siap, lalu menjalankan **Kibana** di `http://127.0.0.1:5601`.
   - Klik icon **Globe** pada kartu Kibana untuk membuka dashboard Kibana di browser.
3. **Ubah Konfigurasi**
   - Buka tab **Settings**, pilih instance **PostgreSQL**, **Elasticsearch**, atau **Kibana** lewat bar switcher di bagian atas, ubah pengaturan, lalu klik **Save & Apply**.

---

## Struktur Proyek

```text
devtools/
├── Cargo.toml
├── .gitignore
├── ic_app.png                    # Logo & icon window/taskbar aplikasi
├── README.md
├── src/
│   ├── main.rs                   # Entry point native desktop app (eframe)
│   ├── config.rs                 # Konfigurasi TOML (devtools.toml) & katalog rilis
│   ├── downloader.rs             # Streaming HTTP downloader & long-path-safe ZIP extractor
│   ├── logger.rs                 # Thread-safe live log buffer & file logger
│   ├── sql.rs                    # Async native PostgreSQL query runner & CSV exporter
│   ├── service/
│   │   ├── mod.rs                # Trait DevService & ServiceManager (arsitektur modular)
│   │   ├── postgres.rs           # Engine PostgreSQL (initdb, start/stop, password sync, psql)
│   │   ├── elasticsearch.rs      # Engine Elasticsearch (ES_PATH_CONF, JVM heap, tree-kill)
│   │   └── kibana.rs             # Engine Kibana (kibana.yml, encryption key, auto-wait ES)
│   └── ui/
│       ├── mod.rs                # Shell utama, top bar, sidebar, toast, download banner
│       ├── theme.rs              # Tema Obsidian Dark, Phosphor icons, loader ic_app.png
│       ├── services_panel.rs     # Panel Services (PG, Elasticsearch, Kibana) & recent logs
│       ├── query_panel.rs        # SQL Query Workbench (editor, Tables popover, result grid)
│       ├── settings_panel.rs     # Pengaturan multi-service dengan switcher terpadu
│       └── logs_panel.rs         # Live Log Viewer dengan filter, search, & export
└── runtime/                      # Dibuat otomatis saat dijalankan (diabaikan oleh .gitignore)
    ├── devtools.toml
    ├── bin/
    │   ├── postgresql/
    │   ├── elasticsearch/
    │   └── kibana/
    ├── data/
    │   ├── postgresql/
    │   ├── elasticsearch/
    │   └── kibana/
    └── logs/
```

---

## Arsitektur Ekstensibel

Seluruh layanan mengimplementasikan trait `DevService` di [src/service/mod.rs](src/service/mod.rs) sehingga penambahan layanan dev lokal baru (seperti MySQL, Redis, Nginx, atau PHP) dapat dilakukan secara modular tanpa mengubah struktur inti aplikasi.
