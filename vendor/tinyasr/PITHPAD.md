# Where this comes from

The Rust source of [TinyASR](https://github.com/dkaraush/tinyasr), unchanged,
at commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (29 December 2026),
under the Apache License 2.0 (see `LICENSE`).

It is copied here rather than used from Git because that repository also
holds every language model (over 1 GB), and rather than from crates.io
because the 0.1.0 published there is GPL-3.0. Only `rustfmt.toml`, this file
and the `[lints.rust]` lines in `Cargo.toml`
were added; the C headers and models were left out.

To update: replace `src/`, `Cargo.toml` and `LICENSE` with a newer commit,
check the licence, and run `cargo run --release -p pithpad-ai --example dictate`.
