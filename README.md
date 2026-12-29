# spool

`spool` is a simple HTTP file upload and download service. 

## Features

- Deduplicated file uploads.
- Content-addressed storage using SHA-256 filenames.
- SQLite metadata storage.
- Streaming downloads with byte-range support, ETags, and conditional requests.

## Planned features

- CORS, Authentication, and user management
- PostgreSQL support
- Metadata caching

## Quick Start:
to upload a file, use the following command:
```sh
curl -X POST http://localhost:3000/upload \
  -F "file=@./really-cool.png"
```

to download a file, use the following command:
```sh
curl http://localhost:3000/<file_hash> --output downloaded-file
```
(or use a browser)

Check out the [full quick guide](docs/getting-started.md) for details on setting up `spool`.

## Running Spool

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

Container support is not currently included.

## Deployment 

don't even try yet. We are NOT production ready.

## License

`spool` is licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE) for attribution notices.

Note: the bundled `crates/complite` and `crates/tempiofile` crates are licensed under the MIT License (see `crates/complite/Cargo.toml` and `crates/tempiofile/Cargo.toml`).
