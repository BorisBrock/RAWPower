# Contributing

Bug reports and ideas are welcome as [issues](https://github.com/BorisBrock/RawPower/issues).
To build the app, see [Install](https://borisbrock.github.io/RawPower/start/install/)
in the help.

## Tests

```sh
cargo test                  # without a GPU
cargo test -- --ignored     # the tests that need a GPU
```

For every pull request that changes the code, GitHub Actions runs the tests that do
not need a GPU, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`.

## License

Raw Power is under the [GNU AGPL 3.0](LICENSE), and the crates in `demosaic`, `denoise`, `jxl` and `merge` are
under the [MIT license](licenses/RawPower-crates-MIT.txt). By contributing, you agree that your
changes are under the license of the part they belong to. Do not copy code under the GPL or AGPL into
the four crates.

## Releases

Push a tag such as `v1.2.0`. See [`packaging`](packaging/README.md).

## Adding cameras and colour spaces

Tone curves of cameras and the known colour spaces are lists in
[`src/profile.rs`](src/profile.rs). A curve can be for one model, or for all
models of a manufacturer; other cameras use a default curve. RAW files only need them if
they cannot be compared with the JPEG inside, see [`src/colors.rs`](src/colors.rs).

## Help

The [help](https://borisbrock.github.io/RawPower/) is made with
[Zensical](https://zensical.org) from the files in [`docs`](docs), and published
when they change on `main`. To see your changes while you write:

```sh
pip install -r requirements-docs.txt
zensical serve
```
