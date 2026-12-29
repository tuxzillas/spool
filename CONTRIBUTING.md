# Welcome

Thanks for taking an interest in `spool`! We welcome contributions from anyone and everyone. Before you start, please take a moment to read through this guide to understand how to contribute effectively.

## Reporting Bugs & Suggesting Features

- Check existing issues and PRs first to avoid duplicates.
- For **bugs**, include steps to reproduce, expected vs. actual behavior, and your OS/environment details.
- For **new features or large changes**, please open an issue first to discuss the approach before investing time in a PR.

# Getting Started

If you haven't already, install the `rust` toolchain, which you can get [here](https://rustup.rs/). Once that's settled, clone the repository into your desired directory:

```sh
git clone https://github.com/tuxzillas/spool.git
```

and compile: 

```sh
cd spool
cargo build --release
target/release/spool
```

# Making Changes

Create a new branch or fork the repository.
Keep changes focused and small. 
Add or update tests where applicable. 
Run `cargo fmt` and `cargo clippy` before pushing upstream.

# Creating a Pull Request
Clearly describe what changed and why.
Reference any related issue (e.g., Fixes #16).
Ensure all CI checks are go before requesting a review.



By contributing, you agree that your contributions will be licensed under the [Apache License 2.0](./LICENSE) (see Section 5, Submission of Contributions).
