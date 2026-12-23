# The cargo-vet store (`supply-chain/`)

`supply-chain/` is the cargo-vet store for the Rust helper (2.0). It is checked in CI only,
by the `supply-chain` job of `.github/workflows/tests.yml`, with `cargo-vet vet --locked`.
The folder is protected: it changes only with the maintainer's go.

## Format

cargo-vet checks that every store file is exactly in its own format and fails with "A file in the
store is not correctly formatted" otherwise. So the store files hold no comments of ours: each one
starts with a blank line and cargo-vet's own header (`# cargo-vet config file`,
`# cargo-vet audits file`, `# cargo-vet imports lock`), and cargo-vet would drop any other comment.
The folder holds only those three files; this explanation lives here instead.
`tests/test_packaging.py` checks both.

## Imports

There are no imports yet. The Mozilla, Google and Bytecode Alliance audit sets need a network
fetch, which is its own maintainer-approved step:

```sh
cargo vet import mozilla https://raw.githubusercontent.com/mozilla/supply-chain/main/audits.toml
cargo vet import google https://raw.githubusercontent.com/google/supply-chain/main/audits.toml
cargo vet import bytecode-alliance https://raw.githubusercontent.com/bytecodealliance/wasmtime/main/supply-chain/audits.toml
cargo vet prune   # drops the exemptions the imports now cover; writes imports.lock
```

## Exemptions

Until then every third-party crate in `Cargo.lock` is an exemption in `config.toml` at its exact
version. `cargo vet --locked` still fails on any crate or version that is neither audited nor
exempted. The security-auditor review signs off every exemption.
