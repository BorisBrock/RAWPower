# Working on Raw Power

A RAW photo editor in Rust with egui and wgpu. See `README.md` and `CONTRIBUTING.md`.

## Keep it quick and the laptop cool

Development happens on a laptop. Builds and tests use all cores, so run as little as is needed
to trust the change.

1. **While working:** only `cargo check`, and the tests for what you change:
   `cargo test histogram`, or `cargo test -- --ignored histogram` for those that need a GPU.
2. **Once, at the end:** `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and
   `cargo test` (under a minute). CI runs the same.
3. **Do not run all GPU tests** (`cargo test -- --ignored`) by default: they take 2.5 minutes at
   full load. Run those related to the change. Only if it affects drawing in general
   (`gpu.rs`, `develop.wgsl`), run all of them, once, at the end.
4. **Release builds** (`--release`) only to measure speed, and at most once per change. They keep
   all cores busy for over a minute.
5. **Never at the same time:** several builds or test runs.
6. If a test fails, run only that one again. Ask before anything expensive, such as
   building an older version to compare, or repeating all GPU tests.
7. Changes to only the help, concepts or comments need no build and no tests.

`target` is many GB. Do not copy it, and least of all to `/tmp`, which is in memory.

## Making changes

- Prefer the smallest change that solves the task. For big features, write a concept in
  `concepts/` first, and implement it when the user agrees.
- Say early if something takes longer than expected, and why.
- The user interface must never wait: no slow work on its thread, and no rayon there either, as
  its threads may be busy for seconds with jobs such as the search for dust.
- UI tests are in `src/tests.rs`, others next to the code. Tests that need a GPU are `#[ignore]`.
- If the user sees a difference, update the help in `docs/`, including
  `docs/reference/shortcuts.md` for new keys. Use short, simple sentences.
- The pictures in the help come from the test `tests::screenshot`, which writes to `target/`. Only
  renew them if they would be misleading.
- Do not commit unless asked.
