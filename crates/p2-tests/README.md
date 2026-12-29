# Rust tests

Put all first-party Rust tests here. Folders use the package name and mirror the subject under test.

## Private unit tests

Use `unit/<package>/<subject>.rs`. For a group with several files, use a folder with
`mod.rs` and child modules. The owning crate compiles these files with test-only access.
For example, the following declaration in `p2-unreal/src/entry.rs` loads its private cases.

```rust
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/entry/mod.rs"]
mod tests;
```

Keep the path relative to the declaring file. Use `use super::*;` or import only what
the module needs. Shared test-only items that must live in the parent scope use
`#[cfg(test)]` with `include!` and a subject-specific `support.rs`. Prefer the ordinary
module form for new tests. Add unit dependencies to the owning package's dev-dependencies.

Run `cargo test -p p2-unreal --lib entry::` for the example or
`cargo test --workspace --lib` for the library suite. Binary tests use the owning
package's `--bin <name>` target. Some of those require an installation or a GPU.

See also [the Entry tests](unit/p2-unreal/entry/mod.rs).

## Integration and shader tests

Use `tests/<package>/<subject>.rs` and add a `[[test]]` entry in [Cargo.toml](Cargo.toml).
Give each target a unique name. Prefix ambiguous names with the package subject, such as
`unreal_install`. Use a subfolder for shared helpers or baselines. All integration tests
run from the `p2-tests` package directory. Resolve source and asset paths accordingly.

Run `cargo test -p p2-tests --test shaders_compile` for the CPU shader checks.
Use `cargo check --workspace --all-targets` to type-check every target without running
the GPU or installation suites. Keep GPU tests ignored and skip install-dependent cases
when `P2_GAME_DIR` is absent.

See also [the CPU shader tests](tests/p2-render/shaders_compile.rs).
