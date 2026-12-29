# Contributing

`docs/ARCHITECTURE.md` explains the parts. Rules about networks, safety and files belong into `crates/core`, never into an app.

```sh
cargo test                                        # engine, and a client that breaks the rules
cargo build --release && scripts/lab.sh           # real programs on a virtual network: loss, pulled cables, crashes (Linux)
LAB_DIR=~/tmp scripts/lab.sh bench                # speeds; compare before and after on the same computer
cargo clippy --all-targets
```

- A fix comes with a test that fails without it.
- Performance changes come with numbers from before and after.
- A change on the wire that old versions do not understand needs a new protocol version.
- `docs/COMPATIBILITY.md` lists something as working only after somebody tried it on that system.

Contributions are licensed as the project is: MIT or Apache-2.0, at the user's choice.
