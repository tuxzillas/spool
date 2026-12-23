# Spool

Spool is a self-hosted file upload and download service written in Rust. It stores uploaded files under their SHA-256 digest and keeps file metadata in SQLite.

The project is under active development. Its current implementation uses the Compio runtime, Tako for HTTP handling, and Complite for asynchronous SQLite access.

## Features

- Multipart file uploads through `POST /upload`.
- Content-addressed storage using SHA-256 filenames.
- SQLite metadata storage, with migrations applied when the database connection is initialized.
- MIME type detection using file contents, with request metadata and filename-based fallbacks.
- Streaming downloads with byte-range support, ETags, and conditional requests.
- Configurable upload size and connection limits.
- A 30-second idle timeout while receiving upload data.

## Requirements

- Rust with support for the 2024 edition.
- A writable directory for uploaded files.
- A SQLite database path writable by the Spool process.

## Configuration

Spool reads `spool.toml` from the current working directory. The configuration is split into `[server]`, `[database]`, and `[logging]` sections:

```toml
[server]
address = "0.0.0.0:3000"
max_file_size_bytes = 1073741824
storage_path = "/var/lib/spool/files"
max_connections = 512

[database]
reader_threads = 4
busy_timeout_millis = 5000
synchronous = "normal"

[logging]
output = "stdout"
file = "spool.log"
```

### Server settings

| Setting | Description |
| --- | --- |
| `address` | Address and port to bind the HTTP server to. |
| `max_file_size_bytes` | Maximum size of an uploaded file, in bytes. |
| `storage_path` | Directory where uploaded files are stored. Create it before starting Spool. |
| `max_connections` | Maximum number of concurrent server connections. Defaults to `512`. |

Multipart framing is allowed an additional 64 KiB beyond the configured file-size limit. The upload handler accepts one multipart part, named `file`.

### Database settings

Spool currently supports SQLite through Complite. Database connection settings are optional:

| Setting | Description |
| --- | --- |
| `reader_threads` | Number of dedicated SQLite reader threads. Defaults to available hardware parallelism. |
| `busy_timeout_millis` | SQLite busy timeout in milliseconds. Defaults to `5000`. |
| `synchronous` | SQLite synchronous mode: `OFF`, `NORMAL`, `FULL`, or `EXTRA`. Defaults to `NORMAL`. |

Set the database location with `DATABASE_URL`. For example, create a `.env` file in the working directory:

```dotenv
DATABASE_URL=sqlite://spool.db?mode=rwc
```

The database file is relative to the working directory in this example. Spool initializes the database schema when it connects.

### Logging settings

Logging settings are optional:

| Setting | Description |
| --- | --- |
| `output` | Where logs go: `stdout`, `file`, `both`, or `off`. Defaults to `stdout`. |
| `file` | Log file used by `file` and `both`. New logs are added to the end, so restarting keeps the old ones. Defaults to `spool.log`. |

Spool logs `INFO` and above. Set `RUST_LOG` to change the level, for example `RUST_LOG=debug`. The log file is not rotated or trimmed.

## Running Spool

Create the storage directory and configure the database URL:

```sh
mkdir -p /var/lib/spool/files
```

Then start the server from the directory containing `spool.toml` and `.env`:

```sh
cargo run
```

For an optimized build:

```sh
cargo build --release
./target/release/spool
```

The server listens on the address configured in `spool.toml`.

## HTTP API

### `GET /`

Returns a basic service greeting.

### `POST /upload`

Accepts a multipart form containing one file field named `file`.

Example:

```sh
curl -X POST http://localhost:3000/upload \
  -F "file=@./example.png"
```

A successful upload returns `201 Created` with a JSON string containing the file URL. The file is stored under its lowercase SHA-256 digest. Uploading identical content again reuses the existing stored file.

The server enforces `max_file_size_bytes` against the file payload itself. Requests that exceed the limit are rejected with `413 Payload Too Large`; malformed multipart requests are rejected with `400 Bad Request`. Uploads that stop sending data for 30 seconds are rejected with `408 Request Timeout`.

### `GET /{file_hash}`

Retrieves a file by its 64-character hexadecimal SHA-256 digest.

Example:

```sh
curl http://localhost:3000/<file_hash> --output downloaded-file
```

Responses include the recorded `Content-Type`, an ETag derived from the file hash, and `Accept-Ranges: bytes`. Single byte ranges and conditional requests are supported. Files are sent with:

- `Content-Disposition: attachment`
- `X-Content-Type-Options: nosniff`

These headers tell browsers to download uploaded content rather than interpret it as a document. They do not make arbitrary uploaded files safe to serve from a trusted application origin.

## Deployment and security

Treat every upload as untrusted content. Before exposing Spool to untrusted clients:

- Serve it from a dedicated origin that does not share cookies or credentials with trusted applications.
- Put it behind appropriate network controls.
- Account for disk usage and backups for both the file store and the SQLite database.
- Do not assume that upload size limits replace quotas or rate limiting.

Authentication, authorization, per-user storage management, quotas, and rate limiting are not currently implemented. Anyone who can reach the upload endpoint can submit files within the configured size limit.

## Development status

Spool is experimental and its interfaces and configuration may change. Container support is not currently included.
